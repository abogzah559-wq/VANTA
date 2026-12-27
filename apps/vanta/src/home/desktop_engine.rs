//! The Desktop page's Wallpaper Engine library (`07` P3.2): the wallpapers
//! found ([`wallpaper_engine::library`], read on a thread when the page
//! first shows the source, again each time the window opens), searched by
//! their titles and tags, filtered by kind, tag and collection, as tiles of
//! their previews (the first [`FIRST`], then Show all). The chosen one's
//! rows put it in My collection and in a collection of the user's own
//! (`Settings::desktop.library`). Nothing of Wallpaper Engine's is changed
//! or started here.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use image::RgbImage;
use vanta_core::desktop::Library;
use vanta_core::settings::Settings;
use vanta_core::wallpaper_engine::{self, Wallpaper, KINDS};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Insets, Kind, NodeId, Props, Size, Stack, Tree};
use vanta_ui::text::Style;
use vanta_ui::tokens::widget::RING_SMALL;
use vanta_ui::tokens::{radius, space, TEXT_PRIMARY, TEXT_TERTIARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::field::TextField;
use vanta_ui::widgets::frame::{Card, EmptyState, SettingRow, Tile, Trailing};
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::picture::Picture;
use vanta_ui::widgets::progress::{Spin, Spinner};
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::status::{Badge, FilterChips, Tone};
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result as WinResult;

use super::desktop::{
    choose_engine, cover, group, pixels, poster, rebuild_later, row, save, thumb, want_thumb,
};
use crate::i18n::{tr, trn};

/// Tiles shown before Show all.
const FIRST: usize = 24;

/// A tile's preview, DIP: 16:9.
const PREVIEW: (f32, f32) = (180.0, 101.0);

/// The preview's pixels across (twice its DIPs, for a sharp tile).
const PREVIEW_PX: u32 = 360;

/// The kinds' names, in [`KINDS`]' order.
const KIND_NAMES: [&str; 4] = ["Video", "Scene", "Web", "Application"];

/// Which wallpapers the library shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Shelf {
    #[default]
    All,
    /// My collection.
    Mine,
    /// One of the user's collections, by its place.
    Collection(usize),
}

/// What the library shows: the words searched (each in the title or a
/// tag), the kinds (none chosen: every kind), a tag, the shelf.
#[derive(Debug, Clone, Default, PartialEq)]
struct Filter {
    query: String,
    kinds: [bool; 4],
    tag: Option<String>,
    shelf: Shelf,
}

impl Filter {
    fn shows(&self, w: &Wallpaper, library: &Library) -> bool {
        let kind = !self.kinds.contains(&true)
            || KINDS
                .iter()
                .zip(self.kinds)
                .any(|(k, on)| on && w.kind == *k);
        let tag = self
            .tag
            .as_ref()
            .is_none_or(|t| w.tags.iter().any(|x| x.eq_ignore_ascii_case(t)));
        let shelf = match self.shelf {
            Shelf::All => true,
            Shelf::Mine => library.keeps(&w.id),
            Shelf::Collection(i) => library
                .collections
                .get(i)
                .is_some_and(|c| c.items.contains(&w.id)),
        };
        let title = w.title.to_lowercase();
        let words = self.query.split_whitespace().all(|word| {
            let word = word.to_lowercase();
            title.contains(&word) || w.tags.iter().any(|t| t.to_lowercase().contains(&word))
        });
        kind && tag && shelf && words
    }
}

/// Every tag in `found`, once (as first written), by name.
fn tags(found: &[Wallpaper]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for t in found.iter().flat_map(|w| &w.tags) {
        if !all.iter().any(|a| a.eq_ignore_ascii_case(t)) {
            all.push(t.clone());
        }
    }
    all.sort_by_key(|t| t.to_lowercase());
    all
}

/// A kind's name, as the badge says it.
fn kind_name(kind: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .position(|k| *k == kind)
        .map(|i| tr(KIND_NAMES[i]))
}

#[derive(Default)]
struct State {
    /// What was found (`None` until read).
    found: Option<Rc<Vec<Wallpaper>>>,
    /// Whether Wallpaper Engine is installed, as read with it.
    installed: bool,
    reading: bool,
    /// Tests: what is found and whether Wallpaper Engine is installed, in
    /// place of this PC's.
    given: Option<(Vec<Wallpaper>, bool)>,
    filter: Filter,
    /// Every match shown, not the first [`FIRST`].
    whole: bool,
    /// The wallpaper a new collection is being named for, by id.
    naming: Option<String>,
    /// The tiles on the page now (their previews come later); the page
    /// keeps them.
    tiles: Weak<Vec<Slot>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Tests: the wallpapers found and whether Wallpaper Engine is installed,
/// in place of this PC's; `None` reads this PC's again. Starts afresh.
pub fn use_library(given: Option<(Vec<Wallpaper>, bool)>) {
    STATE.with(|s| {
        *s.borrow_mut() = State {
            given,
            ..State::default()
        }
    });
}

/// The window opens: the library is read again, the filter starts afresh.
pub(super) fn fresh() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.reading {
            s.found = None;
        }
        s.filter = Filter::default();
        s.whole = false;
        s.naming = None;
    });
}

/// The library once read: read on a thread the first time, and the page
/// built again with it.
fn found() -> Option<Rc<Vec<Wallpaper>>> {
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.found.is_none() {
            if let Some((list, installed)) = s.given.clone() {
                s.found = Some(Rc::new(list));
                s.installed = installed;
            }
        }
        let start = s.found.is_none() && !s.reading;
        s.reading |= start;
        start
    });
    if let Some(poster) = poster().filter(|_| start) {
        let started = std::thread::Builder::new()
            .name("vanta-we-library".into())
            .spawn(move || {
                let list = wallpaper_engine::library();
                let installed = wallpaper_engine::find().is_some();
                poster.post(move || {
                    STATE.with(|s| {
                        let mut s = s.borrow_mut();
                        s.reading = false;
                        s.found = Some(Rc::new(list));
                        s.installed = installed;
                    });
                    rebuild_later();
                });
            });
        if let Err(e) = started {
            crate::log::error("desktop", &e);
        }
    }
    STATE.with(|s| s.borrow().found.clone())
}

/// The preview picture of the wallpaper whose `project.json` is `file`.
pub(super) fn preview_of(file: &str) -> Option<String> {
    let listed = STATE.with(|s| {
        s.borrow()
            .found
            .as_ref()
            .and_then(|f| f.iter().find(|w| w.file == file).map(|w| w.preview.clone()))
    });
    listed.unwrap_or_else(|| {
        let path = std::path::Path::new(file);
        let json = std::fs::read_to_string(path).ok()?;
        wallpaper_engine::parse_project(path.parent()?, &json)?.preview
    })
}

/// A preview read for `path`: the tiles showing it take it.
pub(super) fn thumb_ready(path: &str, rgb: &RgbImage) {
    let Some(tiles) = STATE.with(|s| s.borrow().tiles.upgrade()) else {
        return;
    };
    let mut made = None;
    for slot in tiles.iter().filter(|t| *t.preview.borrow() == path) {
        let p = made
            .get_or_insert_with(|| Rc::new(pixels(&cover(rgb, (16, 9), PREVIEW_PX))))
            .clone();
        if let Err(e) = slot.picture.set_pixels(Some(p)) {
            crate::log::error("desktop", &e);
        }
    }
}

/// A tile of the grid, filled with whichever wallpaper matches at its
/// place.
#[derive(Clone)]
struct Slot {
    tile: Tile,
    picture: Picture,
    title: Value,
    /// A badge for each kind; its wallpaper's is in `badge_at`.
    badges: Rc<Vec<Badge>>,
    badge_at: NodeId,
    /// Under it while it needs Wallpaper Engine (`07` P3.3), in `column`.
    needs: Value,
    column: NodeId,
    /// The wallpaper it shows: its `project.json`, and its preview.
    file: Rc<RefCell<String>>,
    preview: Rc<RefCell<String>>,
}

impl Slot {
    fn new(b: &mut Builder, cx: &Rc<Context>) -> WinResult<Self> {
        let tile = Tile::new(cx, b.tree(), "", 0.0)?
            .rounded(radius::SM)
            .inset(b.tree(), 0.0);
        let picture = Picture::sized(cx, b.tree(), PREVIEW.0, PREVIEW.1);
        b.tree().append(tile.content(), picture.node());
        // The words under it, as wide as the preview.
        let words = b.tree().add(
            Kind::Padding(Insets::all(space::SCALE[2])),
            Props {
                min: Size::new(PREVIEW.0, 0.0),
                max: Size::new(PREVIEW.0, f32::INFINITY),
                ..Props::default()
            },
        );
        b.tree().append(tile.content(), words);
        let column = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[1])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(words, column);
        let title = Value::new(cx, b.tree(), "", Style::BODY, TEXT_PRIMARY);
        b.tree().append(column, title.node());
        let badge_at = b.tree().add(
            Kind::Stack(Stack::row().gap(space::SCALE[1]).wrap(space::SCALE[1])),
            Props::default(),
        );
        b.tree().append(column, badge_at);
        let mut badges = Vec::new();
        for name in KIND_NAMES {
            let badge = Badge::new(cx, b.tree(), tr(name), Tone::Neutral)?;
            b.live(badge.clone());
            badges.push(badge);
        }
        let needs = Value::new(
            cx,
            b.tree(),
            tr("Needs Wallpaper Engine"),
            Style::CAPTION,
            TEXT_TERTIARY,
        );
        b.live(needs.clone());
        let file = Rc::new(RefCell::new(String::new()));
        let chosen = Rc::clone(&file);
        tile.on_invoke(move || choose_engine(chosen.borrow().clone()));
        b.live(tile.clone());
        b.live(picture.clone());
        b.live(title.clone());
        Ok(Self {
            tile,
            picture,
            title,
            badges: Rc::new(badges),
            badge_at,
            needs,
            column,
            file,
            preview: Rc::default(),
        })
    }

    /// Shows `w`; `chosen`: the wallpaper on the screen the page chooses
    /// for; `installed`: whether Wallpaper Engine is (all but a video
    /// need it, greyed without it).
    fn fill(&self, tree: &mut Tree, w: &Wallpaper, chosen: bool, installed: bool) -> WinResult<()> {
        let kind = KINDS.iter().position(|k| *k == w.kind);
        let needs = !installed && w.kind != "video";
        self.tile.set_name(&w.title);
        let kind_name = kind.map_or("", |i| tr(KIND_NAMES[i]));
        self.tile.set_description(&if needs {
            let comma = if crate::i18n::is_arabic() {
                "، "
            } else {
                ", "
            };
            format!("{kind_name}{comma}{}", tr("Needs Wallpaper Engine"))
        } else {
            kind_name.to_owned()
        });
        self.tile.set_enabled(!needs)?;
        self.picture.set_dimmed(needs)?;
        self.title
            .set_colour(if needs { TEXT_TERTIARY } else { TEXT_PRIMARY })?;
        self.title.set_text(&w.title)?;
        for (i, badge) in self.badges.iter().enumerate() {
            let attached = tree.parent(badge.node()) == Some(self.badge_at);
            if kind == Some(i) && !attached {
                tree.append(self.badge_at, badge.node());
            } else if kind != Some(i) && attached {
                tree.detach(badge.node());
            }
        }
        let attached = tree.parent(self.needs.node()) == Some(self.column);
        if needs && !attached {
            tree.append(self.column, self.needs.node());
        } else if !needs && attached {
            tree.detach(self.needs.node());
        }
        self.tile.set_chosen(chosen)?;
        *self.file.borrow_mut() = w.file.clone();
        let preview = w.preview.clone().unwrap_or_default();
        let read = thumb(&preview);
        self.picture.set_pixels(
            read.as_ref()
                .map(|t| Rc::new(pixels(&cover(&t.rgb, (16, 9), PREVIEW_PX)))),
        )?;
        if read.is_none() {
            want_thumb(&preview);
        }
        *self.preview.borrow_mut() = preview;
        Ok(())
    }
}

/// The grid and what goes with it.
#[derive(Clone)]
struct Grid {
    grid: NodeId,
    tiles: Rc<Vec<Slot>>,
    /// Show all, under the grid while more match than it holds.
    more: NodeId,
    more_button: Button,
    holder: NodeId,
    /// The empty state, in the holder while nothing matches.
    empty: NodeId,
    /// Whether Wallpaper Engine is installed.
    installed: bool,
}

/// Fills the grid with what `filter` leaves of `found`, in order, as many
/// as it holds.
fn show(
    tree: &mut Tree,
    view: &Grid,
    found: &[Wallpaper],
    library: &Library,
    chosen: &str,
    filter: &Filter,
) -> WinResult<()> {
    let matched: Vec<&Wallpaper> = found.iter().filter(|w| filter.shows(w, library)).collect();
    for slot in view.tiles.iter() {
        if tree.parent(slot.tile.node()) == Some(view.grid) {
            tree.detach(slot.tile.node());
        }
    }
    for (slot, w) in view.tiles.iter().zip(&matched) {
        slot.fill(tree, w, w.file == chosen, view.installed)?;
        tree.append(view.grid, slot.tile.node());
    }
    let rest = matched.len().saturating_sub(view.tiles.len());
    let more_on = tree.parent(view.more) == Some(view.holder);
    if rest > 0 {
        view.more_button
            .set_description(&trn("{} more wallpapers", rest as u64, &[&rest]));
        if !more_on {
            tree.append(view.holder, view.more);
        }
    } else if more_on {
        tree.detach(view.more);
    }
    let grid_on = tree.parent(view.grid) == Some(view.holder);
    let empty_on = tree.parent(view.empty) == Some(view.holder);
    if matched.is_empty() {
        if grid_on {
            tree.detach(view.grid);
        }
        if !empty_on {
            tree.append(view.holder, view.empty);
        }
    } else {
        if empty_on {
            tree.detach(view.empty);
        }
        if !grid_on {
            tree.insert(view.holder, 0, view.grid);
        }
    }
    Ok(())
}

/// The library under `column` for the settings `s`; `chosen` is the
/// `project.json` on the screen the page chooses for.
pub(super) fn build(b: &mut Builder, column: NodeId, s: &Settings, chosen: &str) -> WinResult<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|st| st.borrow_mut().tiles = Weak::new());
    let Some(found) = found() else {
        // A spinner at its end once the wait has lasted 400 ms (`02` §7).
        let spinner = Spinner::new(
            &cx,
            b.tree(),
            tr("Looking for your wallpapers…"),
            Spin::Arcs,
            RING_SMALL,
        )?;
        let r = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Looking for your wallpapers…"),
            None,
            Trailing::Control(spinner.node()),
        )?;
        spinner.start()?;
        b.live(spinner);
        return group(b, column, "Wallpaper Engine library", vec![r]);
    };
    if found.is_empty() {
        let installed = STATE.with(|st| st.borrow().installed);
        let (text, action) = if installed {
            (
                "No Wallpaper Engine wallpapers yet.",
                "Open Wallpaper Engine",
            )
        } else {
            ("Wallpaper Engine is not installed.", "Get Wallpaper Engine")
        };
        let empty = EmptyState::new(&cx, b.tree(), Icon::Monitor, tr(text), tr(action))?;
        empty.action().on_invoke(move || get_engine(installed));
        let card = in_card(b, &cx, empty.node())?;
        heading(b, &cx, column, card)?;
        b.live(empty);
        return Ok(());
    }

    let library = s.desktop.library.clone();
    let (mut filter, whole) = STATE.with(|st| {
        let st = st.borrow();
        (st.filter.clone(), st.whole)
    });
    // A collection deleted meanwhile: all of them.
    if let Shelf::Collection(i) = filter.shelf {
        if i >= library.collections.len() {
            filter.shelf = Shelf::All;
            STATE.with(|st| st.borrow_mut().filter.shelf = Shelf::All);
        }
    }

    let holder = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    let card = in_card(b, &cx, holder)?;
    heading(b, &cx, column, card)?;
    // The search, the tag and the shelf on one line.
    let line = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(holder, line);
    let search = TextField::search(
        &cx,
        b.tree(),
        tr("Search wallpapers"),
        tr("Search wallpapers"),
    )?;
    search.set_text(&filter.query)?;
    b.tree().set_props(search.node(), Props::flex(1.0));
    b.tree().append(line, search.node());
    let labels: Vec<&str> = KIND_NAMES.iter().map(|n| tr(n)).collect();
    let chips = FilterChips::new(&cx, b.tree(), tr("Type"), &labels, &filter.kinds)?.wrap(b.tree());
    b.tree().append(holder, chips.node());

    let layer = b.layer().clone();
    let all_tags = tags(&found);
    let tag_names: Vec<String> = std::iter::once(tr("All tags").to_owned())
        .chain(all_tags.iter().cloned())
        .collect();
    let tag_at = filter
        .tag
        .as_ref()
        .and_then(|t| all_tags.iter().position(|a| a.eq_ignore_ascii_case(t)))
        .map_or(0, |i| i + 1);
    let tag = Select::new(&cx, &layer, b.tree(), tr("Tag"), &tag_names, Some(tag_at))?;
    b.tree().append(line, tag.node());
    let shelf_names: Vec<String> = [tr("All wallpapers"), tr("My collection")]
        .into_iter()
        .map(str::to_owned)
        .chain(library.collections.iter().map(|c| c.name.clone()))
        .collect();
    let shelf_at = match filter.shelf {
        Shelf::All => 0,
        Shelf::Mine => 1,
        Shelf::Collection(i) => i + 2,
    };
    let shelf = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Collection"),
        &shelf_names,
        Some(shelf_at),
    )?;
    b.tree().append(line, shelf.node());
    shelf.on_change(|i| {
        let to = match i {
            0 => Shelf::All,
            1 => Shelf::Mine,
            i => Shelf::Collection(i - 2),
        };
        STATE.with(|st| st.borrow_mut().filter.shelf = to);
        rebuild_later();
    });
    if let Shelf::Collection(i) = filter.shelf {
        // Deleting it leaves its wallpapers where they are.
        let delete = Button::new(&cx, b.tree(), tr("Delete collection"), Variant::Secondary)?;
        delete.on_invoke(move || {
            save(move |s| {
                if i < s.desktop.library.collections.len() {
                    s.desktop.library.collections.remove(i);
                }
            });
            STATE.with(|st| st.borrow_mut().filter.shelf = Shelf::All);
            rebuild_later();
        });
        b.tree().append(line, delete.node());
        b.live(delete);
    }

    // The tiles.
    let grid = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[3]).wrap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(holder, grid);
    let size = if whole {
        found.len()
    } else {
        FIRST.min(found.len())
    };
    let mut tiles = Vec::with_capacity(size);
    for _ in 0..size {
        tiles.push(Slot::new(b, &cx)?);
    }
    let tiles = Rc::new(tiles);
    STATE.with(|st| st.borrow_mut().tiles = Rc::downgrade(&tiles));
    b.keep(Rc::clone(&tiles) as Rc<dyn std::any::Any>);
    let more_button = Button::new(&cx, b.tree(), tr("Show all"), Variant::Secondary)?;
    more_button.on_invoke(|| {
        STATE.with(|st| st.borrow_mut().whole = true);
        rebuild_later();
    });
    let more = b.tree().add(Kind::Stack(Stack::row()), Props::default());
    b.tree().append(more, more_button.node());
    let empty = EmptyState::new(
        &cx,
        b.tree(),
        Icon::Search,
        tr("No wallpaper matches."),
        tr("Show every wallpaper"),
    )?;
    empty.action().on_invoke(|| {
        STATE.with(|st| {
            let mut st = st.borrow_mut();
            st.filter = Filter::default();
            st.whole = false;
        });
        rebuild_later();
    });
    // In the library's card as it is: no card of its own.
    let empty_card = b.tree().add(
        Kind::Stack(Stack::column()),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(empty_card, empty.node());
    let view = Grid {
        grid,
        tiles,
        more,
        more_button: more_button.clone(),
        holder,
        empty: empty_card,
        installed: STATE.with(|st| st.borrow().installed),
    };
    let chosen = chosen.to_owned();
    show(b.tree(), &view, &found, &library, &chosen, &filter)?;

    // The search, the kinds and the tag change the grid in place (the
    // search keeps its focus).
    let apply = {
        let (cx, view, found, library) = (
            Rc::clone(&cx),
            view.clone(),
            Rc::clone(&found),
            library.clone(),
        );
        Rc::new(move || {
            let filter = STATE.with(|st| st.borrow().filter.clone());
            let (view, found, library, chosen) = (
                view.clone(),
                Rc::clone(&found),
                library.clone(),
                chosen.clone(),
            );
            cx.change_tree(move |tree| {
                if let Err(e) = show(tree, &view, &found, &library, &chosen, &filter) {
                    crate::log::error("desktop", &e);
                }
            });
        })
    };
    {
        let apply = Rc::clone(&apply);
        search.on_change(move |text| {
            STATE.with(|st| st.borrow_mut().filter.query = text);
            apply();
        });
    }
    {
        let apply = Rc::clone(&apply);
        chips.on_change(move |on| {
            STATE.with(|st| {
                let mut st = st.borrow_mut();
                for (i, v) in on.into_iter().enumerate().take(KINDS.len()) {
                    st.filter.kinds[i] = v;
                }
            });
            apply();
        });
    }
    {
        let apply = Rc::clone(&apply);
        tag.on_change(move |i| {
            let t = i.checked_sub(1).and_then(|i| all_tags.get(i).cloned());
            STATE.with(|st| st.borrow_mut().filter.tag = t);
            apply();
        });
    }
    b.live(search);
    b.live(chips);
    b.live(tag);
    b.live(shelf);
    b.live(more_button);
    b.live(empty);
    Ok(())
}

/// The library's name over `content` in `column`, as the page's groups.
fn heading(b: &mut Builder, cx: &Rc<Context>, column: NodeId, content: NodeId) -> WinResult<()> {
    let holder = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[2])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(column, holder);
    let label = Label::new(
        cx,
        b.tree(),
        tr("Wallpaper Engine library"),
        Style::BODY_STRONG,
        TEXT_PRIMARY,
    )
    .heading();
    b.tree().append(holder, label.node());
    b.still(label);
    b.tree().append(holder, content);
    Ok(())
}

/// `node` in a card, as the pages' other empty states.
fn in_card(b: &mut Builder, cx: &Rc<Context>, node: NodeId) -> WinResult<NodeId> {
    let card = Card::new(cx, b.tree(), 0.0)?;
    let props = b.tree().props(card.node());
    b.tree().set_props(
        card.node(),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    b.tree().append(card.content(), node);
    let at = card.node();
    b.still(card);
    Ok(at)
}

/// What the wallpaper is: its title, kind and tags.
fn about(w: &Wallpaper) -> String {
    let separator = if crate::i18n::is_arabic() {
        "، "
    } else {
        ", "
    };
    let tags = w.tags.join(separator);
    kind_name(&w.kind)
        .into_iter()
        .chain((!tags.is_empty()).then_some(tags.as_str()))
        .fold(w.title.clone(), |all, part| format!("{all} · {part}"))
}

/// The Background group's rows for Wallpaper Engine, the wallpaper
/// `chosen` (its `project.json`): what it is, My collection, its
/// collection (and a new one's name, while one is being made). Nothing
/// while the library is read or has nothing.
pub(super) fn chosen_rows(
    b: &mut Builder,
    s: &Settings,
    chosen: &str,
    spots: &mut Vec<(&'static str, SettingRow, Option<NodeId>)>,
) -> WinResult<Vec<SettingRow>> {
    let mut rows = Vec::new();
    let Some(found) = found().filter(|f| !f.is_empty()) else {
        return Ok(rows);
    };
    let Some(w) = found.iter().find(|w| w.file == chosen) else {
        let r = row(
            b,
            "Chosen wallpaper",
            Some("None yet: choose one in the library below."),
            Trailing::Nothing,
        )?;
        spots.push(("Chosen wallpaper", r.clone(), None));
        rows.push(r);
        return Ok(rows);
    };
    let cx = Rc::clone(b.cx());
    let library = &s.desktop.library;
    let caption = about(w);
    let r = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Chosen wallpaper"),
        Some(&caption),
        Trailing::Nothing,
    )?;
    spots.push(("Chosen wallpaper", r.clone(), None));
    rows.push(r);

    let keep = Toggle::new(&cx, b.tree(), "")?.on(library.keeps(&w.id));
    let id = w.id.clone();
    keep.on_change(move |on| {
        let id = id.clone();
        save(move |s| s.desktop.library.keep(&id, on));
        rebuild_later();
    });
    let r = row(
        b,
        "In My collection",
        Some("Kept here in VANTA, to find again under My collection."),
        Trailing::Toggle(keep.clone()),
    )?;
    spots.push(("In My collection", r.clone(), Some(keep.node())));
    spots.push(("My collection", r.clone(), Some(keep.node())));
    rows.push(r);

    let made = library.collections.len();
    let names: Vec<String> = std::iter::once(tr("None").to_owned())
        .chain(library.collections.iter().map(|c| c.name.clone()))
        .chain(std::iter::once(tr("New collection…").to_owned()))
        .collect();
    let at = library.collection_of(&w.id).map_or(0, |i| i + 1);
    let layer = b.layer().clone();
    let pick = Select::new(&cx, &layer, b.tree(), tr("In collection"), &names, Some(at))?;
    let id = w.id.clone();
    pick.on_change(move |i| {
        if i == made + 1 {
            STATE.with(|st| st.borrow_mut().naming = Some(id.clone()));
        } else {
            let (id, to) = (id.clone(), i.checked_sub(1));
            save(move |s| s.desktop.library.put(&id, to));
        }
        rebuild_later();
    });
    let r = row(
        b,
        "In collection",
        Some("A collection of your own to find it in."),
        Trailing::Control(pick.node()),
    )?;
    spots.push(("In collection", r.clone(), Some(pick.node())));
    rows.push(r);
    b.live(pick);

    let naming = STATE.with(|st| st.borrow().naming.clone());
    if naming.as_deref() == Some(w.id.as_str()) {
        let field = TextField::new(&cx, b.tree(), tr("Name the collection"), tr("Name"))?;
        let id = w.id.clone();
        field.on_submit(move |name| {
            let id = id.clone();
            save(move |s| {
                let library = &mut s.desktop.library;
                if let Some(i) = library.make(&name) {
                    library.put(&id, Some(i));
                }
            });
            STATE.with(|st| st.borrow_mut().naming = None);
            rebuild_later();
        });
        let r = row(
            b,
            "Name the collection",
            Some("Press Enter to make it."),
            Trailing::Control(field.node()),
        )?;
        rows.push(r);
        b.live(field);
    }
    Ok(rows)
}

/// Where its scene, web and application wallpapers' frame rate and
/// quality are set (`07` P3.5): Wallpaper Engine's own settings, there to
/// open.
pub(super) fn own_settings(
    b: &mut Builder,
    spots: &mut Vec<(&'static str, SettingRow, Option<NodeId>)>,
) -> WinResult<SettingRow> {
    let cx = Rc::clone(b.cx());
    let installed = STATE.with(|st| st.borrow().installed);
    let label = if installed {
        "Open Wallpaper Engine"
    } else {
        "Get Wallpaper Engine"
    };
    let open = Button::new(&cx, b.tree(), tr(label), Variant::Secondary)?;
    open.on_invoke(move || get_engine(installed));
    let r = row(
        b,
        "Frame rate and quality",
        Some("Wallpaper Engine's own settings, for its scene, web and application wallpapers."),
        Trailing::Control(open.node()),
    )?;
    spots.push(("Frame rate and quality", r.clone(), Some(open.node())));
    b.live(open);
    Ok(r)
}

/// Opens Wallpaper Engine when it is installed (it shows its Workshop),
/// else its page in Steam, or on the Steam store in the browser.
fn get_engine(installed: bool) {
    let install = wallpaper_engine::find().filter(|_| installed);
    let done = match install {
        Some(install) => install.launch(),
        // explorer hands steam:// to Steam and https:// to the browser.
        None => std::process::Command::new(vanta_core::tweaks::system_tool("explorer"))
            .arg(wallpaper_engine::store_link())
            .spawn()
            .map(drop)
            .map_err(|e| e.to_string()),
    };
    if let Err(e) = done {
        crate::log::error("desktop", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper(id: &str, title: &str, kind: &str, tags: &[&str]) -> Wallpaper {
        Wallpaper {
            file: format!(r"C:\w\{id}\project.json"),
            id: id.to_owned(),
            title: title.to_owned(),
            kind: kind.to_owned(),
            preview: None,
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            media: None,
        }
    }

    #[test]
    fn the_library_shows_what_the_search_kinds_tag_and_shelf_leave() {
        let sea = paper("1", "Night Sea", "video", &["Nature", "Relaxing"]);
        let city = paper("2", "Neon City", "scene", &["Cyberpunk"]);
        let mut library = Library::default();
        library.keep("2", true);
        let night = library.make("Night").unwrap();
        library.put("1", Some(night));
        let shows = |f: &Filter| {
            [&sea, &city]
                .into_iter()
                .filter(|w| f.shows(w, &library))
                .map(|w| w.id.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(shows(&Filter::default()), ["1", "2"]);
        // Each word in the title or a tag, in any case.
        let search = |q: &str| Filter {
            query: q.to_owned(),
            ..Filter::default()
        };
        assert_eq!(shows(&search("night")), ["1"]);
        assert_eq!(shows(&search("sea relax")), ["1"]);
        assert_eq!(shows(&search("CYBER")), ["2"]);
        assert!(shows(&search("sea neon")).is_empty());
        let kinds = Filter {
            kinds: [false, true, false, false],
            ..Filter::default()
        };
        assert_eq!(shows(&kinds), ["2"]);
        let tag = Filter {
            tag: Some("nature".into()),
            ..Filter::default()
        };
        assert_eq!(shows(&tag), ["1"]);
        let mine = Filter {
            shelf: Shelf::Mine,
            ..Filter::default()
        };
        assert_eq!(shows(&mine), ["2"]);
        let collection = Filter {
            shelf: Shelf::Collection(night),
            ..Filter::default()
        };
        assert_eq!(shows(&collection), ["1"]);
        assert_eq!(
            tags(&[sea.clone(), city.clone(), sea]),
            ["Cyberpunk", "Nature", "Relaxing"]
        );
    }
}
