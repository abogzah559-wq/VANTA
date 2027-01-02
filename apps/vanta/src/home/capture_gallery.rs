//! The gallery (`05` C8), Alt+Z by default
//! ([`vanta_core::shortcut::Action::Gallery`]): a window with what VANTA
//! captured, the newest day first and by game, narrowed by its kind or to
//! the favourites; and the player ([`super::capture_player`]) of the one
//! that was chosen, in the same window.
//!
//! It lists what is on VANTA's own list and still there
//! ([`super::capture_shelf`]): other videos in the folder are not its to
//! show, or to delete. Closed, nothing of it is left.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use vanta_capture::names::What;
use vanta_capture::shelf::Shot;
use vanta_ui::icon::Icon;
use vanta_ui::input::{By, Event, Key, Mods};
use vanta_ui::layout::{Align, Grid, GridCell, Insets, Kind, NodeId, Props, Stack, Track};
use vanta_ui::text::Style;
use vanta_ui::tokens::title_bar::HEIGHT;
use vanta_ui::tokens::{space, Theme, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::ui::Ui;
use vanta_ui::view::{Build, Builder, View};
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::frame::EmptyState;
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::layer::Place;
use vanta_ui::widgets::menu::{Item, Menu};
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::status::FilterChips;
use vanta_ui::widgets::titlebar::{TitleBar, Words};
use vanta_ui::widgets::Widget;
use vanta_ui::window::{Window, WindowOptions};
use windows::core::Result;

use super::capture_player::{self, Player, Read, Wish};
use super::capture_shelf::{self, day_words, Filter, Group};
use super::capture_tile::{self, CaptureTile};
use super::tokens::{WINDOW, WINDOW_MIN};
use super::{capture_files, capture_frames, capture_host, capture_panel};
use crate::i18n::tr;

/// A tile is at least so wide.
const TILE: f32 = 236.0;
/// So many are shown, and so many more each time they are asked for.
const MANY: usize = 48;
/// The window's two parts.
const GRID: usize = 0;
const PLAYER: usize = 1;
/// The window's size changed (winuser.h's `WM_SIZE`).
const WM_SIZE: u32 = 0x0005;

/// What a tile's menu does.
const OPEN_IT: u32 = 1;
const TRIM: u32 = 2;
const FAVOURITE: u32 = 3;
const COPY: u32 = 4;
const FOLDER: u32 = 5;
const DELETE: u32 = 6;

thread_local! {
    static OPEN: RefCell<Option<Rc<Open>>> = RefCell::default();
    /// Light or dark whatever the settings say (the design gate's
    /// pictures).
    static MODE: Cell<Option<Theme>> = const { Cell::new(None) };
    static PLACE: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

/// The gallery while it is open.
struct Open {
    window: Window,
    view: View,
    made: Rc<Made>,
}

/// What plays.
#[derive(Clone)]
struct Playing {
    shot: Shot,
    read: Read,
    trims: bool,
}

struct Made {
    /// What there is; none while it is read the first time.
    shots: RefCell<Option<Vec<Shot>>>,
    filter: Cell<Filter>,
    /// So many are shown.
    most: Cell<usize>,
    /// Tiles beside each other.
    across: Cell<usize>,
    /// Where the part shown goes.
    holder: Cell<Option<NodeId>>,
    tiles: RefCell<Vec<CaptureTile>>,
    /// A video's menu and a screenshot's, and whose is open.
    menus: RefCell<Option<[Menu; 2]>>,
    picked: RefCell<Option<Shot>>,
    playing: RefCell<Option<Playing>>,
    player: RefCell<Option<Player>>,
}

fn current() -> Option<Rc<Open>> {
    OPEN.with(|o| o.borrow().clone())
}

pub fn is_open() -> bool {
    OPEN.with(|o| o.borrow().is_some())
}

/// Its window while it is open (tests).
pub fn window() -> Option<Window> {
    current().map(|o| o.window.clone())
}

/// What it shows to assistive technology (tests).
pub fn snapshot() -> Option<vanta_ui::access::Snapshot> {
    current()?.view.snapshot()
}

/// Its player while something plays (tests).
pub fn player() -> Option<Player> {
    current()?.made.player.borrow().clone()
}

/// Its tiles, in order (tests).
pub fn tiles() -> Vec<CaptureTile> {
    current().map_or_else(Vec::new, |o| o.made.tiles.borrow().clone())
}

/// Opens it light or dark whatever the settings say, until `None` (the
/// design gate's pictures).
#[doc(hidden)]
pub fn picture_in(mode: Option<Theme>) {
    MODE.set(mode);
}

/// Tests: its window opens here (physical pixels), off every screen.
pub fn place_at(at: Option<(i32, i32)>) {
    PLACE.set(at);
}

/// Alt+Z: opens it, brings it to the front, or closes it when it is there.
pub fn toggle() -> Result<()> {
    match current() {
        Some(open) if open.window.active() => {
            close();
            Ok(())
        }
        _ => open(None),
    }
}

/// Opens it, or brings it to the front; with a file, that plays (`true`:
/// ready to cut a part out).
pub fn open(file: Option<(&Path, bool)>) -> Result<()> {
    let open = match current() {
        Some(open) => open,
        None => {
            let Some(ui) = super::ui_now()? else {
                return Ok(());
            };
            make(&ui)?
        }
    };
    open.window.show(true);
    open.window.take_foreground();
    if let Some((path, trims)) = file {
        let known = capture_files::listed();
        let shot = known.into_iter().find(|s| s.path == path);
        play(&open, shot.unwrap_or_else(|| unlisted(path)), trims);
    }
    Ok(())
}

/// A file that is not on the list (any more), as the player shows it.
fn unlisted(path: &Path) -> Shot {
    let meta = std::fs::metadata(path).ok();
    let made = meta.as_ref().and_then(|m| m.modified().ok());
    let since = made.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    let is_picture = vanta_capture::shot::is_picture(path);
    Shot {
        path: path.to_path_buf(),
        what: if is_picture {
            What::Screenshot
        } else {
            What::Clip
        },
        made: since.map_or(0, |d| d.as_secs()),
        size: meta.map_or(0, |m| m.len()),
        favourite: false,
    }
}

/// Closes it: nothing of it is left.
pub fn close() {
    let Some(open) = OPEN.with(|o| o.borrow_mut().take()) else {
        return;
    };
    if let Some(player) = open.made.player.borrow_mut().take() {
        player.let_go();
    }
    open.made.tiles.borrow_mut().clear();
    open.made.menus.borrow_mut().take();
    open.window.close();
    capture_frames::forget_unshown();
    if let Some(app) = super::App::running() {
        app.gone();
    }
}

fn make(ui: &Rc<Ui>) -> Result<Rc<Open>> {
    let theme = MODE.get().unwrap_or_else(super::appearance::theme);
    let window = Window::new(
        ui,
        &WindowOptions {
            title: tr("Gallery"),
            size: WINDOW,
            theme,
            title_bar: Some(HEIGHT),
            position: PLACE.get(),
            hidden: true,
            ..WindowOptions::default()
        },
    )?;
    window.set_min_size(Some(WINDOW_MIN));
    let made = Rc::new(Made {
        shots: RefCell::default(),
        filter: Cell::default(),
        most: Cell::new(MANY),
        across: Cell::new(across(window.size().0)),
        holder: Cell::new(None),
        tiles: RefCell::default(),
        menus: RefCell::default(),
        picked: RefCell::default(),
        playing: RefCell::default(),
        player: RefCell::default(),
    });
    let build: Build = {
        let made = Rc::clone(&made);
        Rc::new(move |b| build(b, &made))
    };
    let view = View::new(
        ui,
        &window,
        theme,
        super::direction(),
        super::menu::words(),
        build,
    )?;
    window.set_glass(ui, super::appearance::background())?;
    view.on_input(|_, event| input(event));
    let later = Rc::clone(ui);
    window.on_close(move || {
        // After the message: its window goes in its turn.
        let _ = later.after(Duration::ZERO, close);
        false
    });
    window.on_seen(|seen| {
        if let (false, Some(player)) = (seen, player()) {
            player.pause();
        }
    });
    let sizes = Rc::clone(ui);
    window.on_message(WM_SIZE, move |_, _| {
        let _ = sizes.after(Duration::ZERO, sized);
    });
    let open = Rc::new(Open { window, view, made });
    OPEN.with(|o| *o.borrow_mut() = Some(Rc::clone(&open)));
    listed_again();
    Ok(open)
}

/// The app's look, its language or its text is another (`always`: not
/// only light or dark): it is built again in it.
pub(super) fn restyle(theme: Theme, always: bool) -> Result<()> {
    let Some(open) = current() else {
        return Ok(());
    };
    if !always && open.view.theme() == theme {
        return Ok(());
    }
    if let Some(player) = open.made.player.borrow_mut().take() {
        player.let_go();
    }
    open.window.set_title(tr("Gallery"))?;
    let (direction, words) = (super::direction(), super::menu::words());
    open.view.restyle(theme, direction, words)
}

/// So many tiles beside each other in a window `w` wide.
fn across(w: f32) -> usize {
    let room = w - 2.0 * space::PAGE_GUTTER + space::CARD_GAP;
    ((room / (TILE + space::CARD_GAP)) as usize).max(1)
}

/// The window's size is another: another number of tiles may fit.
fn sized() {
    let Some(open) = current() else {
        return;
    };
    let n = across(open.window.size().0);
    if open.made.across.replace(n) != n && open.made.playing.borrow().is_none() {
        show(&open);
    }
}

/// What was saved is another, or the first time: it is read again.
pub fn listed_again() {
    let Some(open) = current() else {
        return;
    };
    capture_shelf::read(open.view.ui(), |shots| {
        let Some(open) = current() else {
            return;
        };
        let same = open.made.shots.borrow().as_ref() == Some(&shots);
        *open.made.shots.borrow_mut() = Some(shots);
        if !same && open.made.playing.borrow().is_none() {
            show(&open);
        }
    });
}

/// Windows cannot play what is on show: it says so.
pub(super) fn player_refused() {
    let Some(open) = current() else {
        return;
    };
    if let Some(playing) = open.made.playing.borrow_mut().as_mut() {
        playing.read = Read::Nothing;
    }
    show(&open);
}

/// Plays `shot` in the window, once it is read.
fn play(open: &Rc<Open>, shot: Shot, trims: bool) {
    let of = shot.clone();
    let file = shot.path.clone();
    capture_player::read(open.view.ui(), file, move |read| {
        let Some(open) = current() else {
            return;
        };
        *open.made.playing.borrow_mut() = Some(Playing {
            shot: of,
            read,
            trims,
        });
        show(&open);
        let first = open.made.player.borrow().as_ref().and_then(Player::first);
        open.window.focus(first, None);
    });
}

/// The gallery again, and the tile that was open has the focus.
fn back(open: &Rc<Open>) {
    let was = open.made.playing.borrow_mut().take();
    if let Some(player) = open.made.player.borrow_mut().take() {
        player.let_go();
    }
    show(open);
    let node = was.and_then(|p| {
        let tiles = open.made.tiles.borrow();
        let tile = tiles.iter().find(|t| t.shot.path == p.shot.path)?;
        Some(tile.tile.node())
    });
    if node.is_some() {
        open.window.focus(node, None);
    }
}

/// Makes the part that is to show, and lets the other go.
fn show(open: &Rc<Open>) {
    let made = Rc::clone(&open.made);
    let (key, other) = if made.playing.borrow().is_some() {
        (PLAYER, GRID)
    } else {
        (GRID, PLAYER)
    };
    if let Some(player) = made.player.borrow_mut().take() {
        player.let_go();
    }
    let shown = open
        .view
        .drop_part(other)
        .and_then(|_| open.view.part(key, |b| part(b, &made)));
    match shown {
        Ok(true) => {}
        Ok(false) => {
            // It is being built: once it is.
            let _ = open.view.ui().after(Duration::ZERO, || {
                if let Some(open) = current() {
                    show(&open);
                }
            });
        }
        Err(e) => crate::log::error("gallery", &e),
    }
}

fn build(b: &mut Builder, made: &Rc<Made>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let words = Words {
        title: tr("Gallery"),
        minimize: tr("Minimise"),
        maximize: tr("Maximise"),
        restore: tr("Restore"),
        close: tr("Close"),
    };
    let bar = TitleBar::new(&cx, b.tree(), &words, None)?;
    let (top, node) = (b.top(), bar.node());
    b.tree().append(top, node);
    bar.use_tips(b.tips())?;
    b.live(bar);
    b.page_under(HEIGHT);
    let fill = Props::aligned(Align::Stretch, Align::Stretch);
    let holder = b.tree().add(Kind::Overlay, fill);
    let page = b.page();
    b.tree().append(page, holder);
    made.holder.set(Some(holder));
    let key = if made.playing.borrow().is_some() {
        PLAYER
    } else {
        GRID
    };
    b.part(key, |b| part(b, made))
}

/// The part that is to show, in its place.
fn part(b: &mut Builder, made: &Rc<Made>) -> Result<NodeId> {
    let playing = made.playing.borrow().clone();
    made.tiles.borrow_mut().clear();
    made.menus.borrow_mut().take();
    let node = match playing {
        Some(p) => {
            let wishes = Rc::new(wished);
            let (player, node) = capture_player::build(b, &p.shot, &p.read, p.trims, wishes)?;
            *made.player.borrow_mut() = Some(player);
            node
        }
        None => grid(b, made)?,
    };
    if let Some(holder) = made.holder.get() {
        b.tree().append(holder, node);
    }
    Ok(node)
}

// ------------------------------------------------------------ the grid

fn grid(b: &mut Builder, made: &Rc<Made>) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let fill = || Props::aligned(Align::Stretch, Align::Stretch);
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4]).align(Align::Stretch)),
        fill(),
    );
    head(b, made, column)?;

    let content = b.tree().add(
        Kind::Padding(Insets {
            start: space::PAGE_GUTTER,
            top: 0.0,
            end: space::PAGE_GUTTER,
            bottom: space::SCALE[8],
        }),
        Props::aligned(Align::Stretch, Align::Start),
    );
    let groups_node = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[6]).align(Align::Stretch)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(content, groups_node);
    let scroll = ScrollView::new(&cx, b.tree(), content, tr("Your captures"))?;
    let node = scroll.node();
    b.tree().set_props(
        node,
        Props {
            flex: 1.0,
            ..fill()
        },
    );

    let shots = made.shots.borrow().clone();
    let Some(shots) = shots else {
        // They are being read: a moment.
        b.tree().append(column, node);
        b.live(scroll);
        return Ok(column);
    };
    let (groups, more) = capture_shelf::groups(&shots, made.filter.get(), made.most.get());
    if groups.is_empty() {
        let empty = nothing(b, made, shots.is_empty())?;
        b.tree().append(column, empty);
        return Ok(column);
    }
    b.tree().append(column, node);
    let today = chrono::Local::now().date_naive();
    for group in &groups {
        let node = group_of(b, made, group, today)?;
        b.tree().append(groups_node, node);
    }
    if more > 0 {
        let older = Button::new(&cx, b.tree(), tr("Show older"), Variant::Secondary)?;
        let node = older.node();
        b.tree().set_props(
            node,
            Props {
                align: Some((Align::Center, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(groups_node, node);
        older.on_invoke(|| {
            if let Some(open) = current() {
                open.made.most.set(open.made.most.get() + MANY);
                later(show);
            }
        });
        b.live(older);
    }
    scroll.take_window_keys();
    b.live(scroll);
    *made.menus.borrow_mut() = Some([menu(b, true)?, menu(b, false)?]);
    Ok(column)
}

/// Runs `f` once the event under way is done with.
fn later(f: impl FnOnce(&Rc<Open>) + 'static) {
    let Some(open) = current() else {
        return;
    };
    let _ = open.view.ui().after(Duration::ZERO, move || {
        if let Some(open) = current() {
            f(&open);
        }
    });
}

/// The window's name, what narrows it, and the way to the folder and the
/// settings.
fn head(b: &mut Builder, made: &Rc<Made>, column: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let pad = b.tree().add(
        Kind::Padding(Insets {
            start: space::PAGE_GUTTER,
            top: 0.0,
            end: space::PAGE_GUTTER,
            bottom: 0.0,
        }),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(column, pad);
    let row = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(pad, row);
    let names = [
        tr("Clips"),
        tr("Recordings"),
        tr("Screenshots"),
        tr("Favourites"),
    ];
    let on = made.filter.get().chips();
    let chips = FilterChips::new(&cx, b.tree(), tr("Show only"), &names, &on)?;
    let node = chips.node();
    b.tree().set_props(
        node,
        Props {
            flex: 1.0,
            ..Props::default()
        },
    );
    b.tree().append(row, node);
    chips.on_change(|on| {
        if let Some(open) = current() {
            open.made.filter.set(Filter::of_chips(&on));
            open.made.most.set(MANY);
            later(show);
        }
    });
    b.live(chips);
    let does: [(Icon, &str, fn()); 2] = [
        (
            Icon::Folder,
            tr("Open the folder"),
            capture_files::show_there,
        ),
        (Icon::Settings, tr("All capture settings"), settings),
    ];
    for (icon, name, does) in does {
        let button = IconButton::new(&cx, b.tree(), icon, name, Variant::Ghost)?.large();
        b.tip(button.node(), name);
        b.tree().append(row, button.node());
        button.on_invoke(does);
        b.live(button);
    }
    Ok(())
}

/// The Capture page.
fn settings() {
    let shown = super::App::running().map(|a| a.show_option("Instant replay", "Capture"));
    if let Some(Err(e)) = shown {
        crate::log::error("gallery", &e);
    }
}

/// A game's captures of a day, under their heading.
fn group_of(
    b: &mut Builder,
    made: &Rc<Made>,
    group: &Group,
    today: chrono::NaiveDate,
) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3]).align(Align::Stretch)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    let row = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(column, row);
    let game = Label::new(&cx, b.tree(), &group.game, Style::BODY_STRONG, TEXT_PRIMARY);
    let day = day_words(group.day, today);
    let day = Label::new(&cx, b.tree(), day, Style::CAPTION, TEXT_SECONDARY);
    for label in [game.heading(), day] {
        b.tree().append(row, label.node());
        b.still(label);
    }
    let across = made.across.get();
    let grid = b.tree().add(
        Kind::Grid(
            Grid::new(vec![Track::Flex(1.0); across]).gaps(space::CARD_GAP, space::CARD_GAP),
        ),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(column, grid);
    for (i, shot) in group.shots.iter().enumerate() {
        let time = capture_tile::time_of(shot);
        let line = capture_tile::kind_and_size(shot);
        let made_one = capture_tile::build(b, shot, (&time, &line), true)?;
        let node = made_one.tile.node();
        b.tree().set_props(
            node,
            Props {
                cell: GridCell::at(i / across, i % across),
                ..Props::aligned(Align::Stretch, Align::Start)
            },
        );
        b.tree().append(grid, node);
        let of = shot.clone();
        made_one.tile.on_invoke(move || {
            let of = of.clone();
            later(move |open| play(open, of, false));
        });
        if let Some(more) = &made_one.more {
            let of = shot.path.clone();
            more.on_invoke(move || open_menu(&of, None, true));
        }
        made.tiles.borrow_mut().push(made_one);
    }
    Ok(column)
}

/// What stands there when there is nothing to show: at all, or of what was
/// asked for.
fn nothing(b: &mut Builder, _made: &Rc<Made>, at_all: bool) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let room = b.tree().add(
        Kind::Overlay,
        Props {
            flex: 1.0,
            ..Props::aligned(Align::Stretch, Align::Stretch)
        },
    );
    let (line, action) = if at_all {
        (
            tr("What you capture shows here."),
            tr("Open the capture panel"),
        )
    } else {
        (tr("Nothing here is of that kind."), tr("Show everything"))
    };
    let state = EmptyState::new(&cx, b.tree(), Icon::Video, line, action)?;
    let node = state.node();
    b.tree().set_props(
        node,
        Props {
            align: Some((Align::Center, Align::Center)),
            ..Props::default()
        },
    );
    b.tree().append(room, node);
    state.action().on_invoke(move || {
        if at_all {
            if let Err(e) = capture_panel::toggle() {
                crate::log::error("gallery", &e);
            }
        } else if let Some(open) = current() {
            open.made.filter.set(Filter::default());
            later(show);
        }
    });
    b.live(state);
    Ok(room)
}

// ------------------------------------------------------------ the menu

/// A tile's menu, of a video or of a screenshot.
fn menu(b: &mut Builder, video: bool) -> Result<Menu> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let mut items = vec![Item::action(OPEN_IT, tr("Open"))];
    items[0] = items[0]
        .clone()
        .icon(if video { Icon::Play } else { Icon::Camera });
    if video {
        items.push(Item::action(TRIM, tr("Trim")).icon(Icon::Scissors));
    }
    items.push(Item::check(FAVOURITE, tr("Favourite"), false));
    items.push(Item::separator());
    items.push(Item::action(COPY, tr("Copy the file")).icon(Icon::Copy));
    items.push(Item::action(FOLDER, tr("Show in folder")).icon(Icon::Folder));
    items.push(Item::separator());
    items.push(
        Item::action(DELETE, tr("Delete"))
            .icon(Icon::Trash)
            .keys("Del"),
    );
    let menu = Menu::new(&cx, &layer, b.tree(), tr("What to do with it"), items)?;
    menu.on_pick(|picked| {
        let shot = current().and_then(|o| o.made.picked.borrow().clone());
        if let Some(shot) = shot {
            later(move |open| chosen(open, picked.id, shot));
        }
    });
    b.floating(menu.clone());
    Ok(menu)
}

/// Opens the menu of the capture `file` at `at`, or under its button.
fn open_menu(file: &Path, at: Option<(f32, f32)>, keyboard: bool) {
    let Some(open) = current() else {
        return;
    };
    let tiles = open.made.tiles.borrow();
    let Some(tile) = tiles.iter().find(|t| t.shot.path == file) else {
        return;
    };
    let menus = open.made.menus.borrow();
    let Some([video, picture]) = menus.as_ref() else {
        return;
    };
    let menu = if tile.shot.what == What::Screenshot {
        picture
    } else {
        video
    };
    if let Err(e) = menu.set_checked(FAVOURITE, tile.shot.favourite) {
        crate::log::error("gallery", &e);
    }
    *open.made.picked.borrow_mut() = Some(tile.shot.clone());
    let under = tile.more.as_ref().map_or(tile.tile.node(), Widget::node);
    let place = at.map(Place::At).or_else(|| {
        let rect = open.view.with_tree(|t| t.absolute(under))?;
        Some(Place::Below(rect))
    });
    if let Some(place) = place {
        menu.open(&open.window, place, keyboard && at.is_none());
    }
}

/// What was chosen in the menu.
fn chosen(open: &Rc<Open>, id: u32, shot: Shot) {
    let file = shot.path.clone();
    if matches!(id, OPEN_IT | TRIM | COPY | FOLDER) && !capture_host::still_there(&file) {
        return;
    }
    match id {
        OPEN_IT => play(open, shot, false),
        TRIM => play(open, shot, true),
        FAVOURITE => {
            favour(&file, !shot.favourite);
        }
        COPY => capture_host::copy(vec![file]),
        FOLDER => crate::report::show_in_explorer(&file),
        DELETE => capture_host::delete(vec![file]),
        _ => {}
    }
}

/// Makes it a favourite, or no longer; whether it is one then.
fn favour(file: &Path, on: bool) -> bool {
    let kept = capture_files::set_favourite(file, on);
    if let Err(e) = &kept {
        crate::log::error("gallery", e);
        super::toasts::say(
            tr("Not saved"),
            tr("The list of captures can't be written."),
        );
    }
    listed_again();
    capture_panel::listed_again();
    on == kept.is_ok()
}

/// What the player asks for.
fn wished(wish: Wish) {
    later(move |open| {
        let Some(shot) = open.made.playing.borrow().as_ref().map(|p| p.shot.clone()) else {
            return;
        };
        let file = shot.path.clone();
        let asks = matches!(wish, Wish::Copy | Wish::Folder | Wish::Open);
        if asks && !capture_host::still_there(&file) {
            return;
        }
        match wish {
            Wish::Back => back(open),
            Wish::Favourite(on) => {
                let is_one = favour(&file, on);
                if let Some(p) = open.made.playing.borrow_mut().as_mut() {
                    p.shot.favourite = is_one;
                }
                let player = open.made.player.borrow().clone();
                if let (Some(player), true) = (player, is_one != on) {
                    player.set_favourite(is_one);
                }
            }
            Wish::Copy => capture_host::copy(vec![file]),
            Wish::Folder => crate::report::show_in_explorer(&file),
            Wish::Open => crate::report::open_file(&file),
            Wish::Delete => {
                back(open);
                capture_host::delete(vec![file]);
            }
        }
    });
}

// ------------------------------------------------------------ the input

fn input(event: &Event) -> Result<()> {
    let Some(open) = current() else {
        return Ok(());
    };
    let player = open.made.player.borrow().clone();
    let shot_at = |node: Option<NodeId>| {
        let tiles = open.made.tiles.borrow();
        let tile = tiles.iter().find(|t| Some(t.tile.node()) == node)?;
        Some(tile.shot.path.clone())
    };
    match (event, player) {
        (Event::Key(_, chord), player) if chord.mods == Mods::NONE => match (chord.key, player) {
            (Key::ESCAPE, Some(p)) if p.trims() => p.trim(false),
            (Key::ESCAPE, Some(_)) => wished(Wish::Back),
            (Key::DELETE, Some(_)) => wished(Wish::Delete),
            (Key::SPACE, Some(p)) => p.toggle(),
            (Key::DELETE, None) => {
                if let Some(file) = shot_at(open.window.focused()) {
                    capture_host::delete(vec![file]);
                }
            }
            _ => {}
        },
        // Space on the timeline.
        (Event::Invoke(_, By::Keyboard), Some(p)) => p.toggle(),
        (Event::ContextMenu(node, at), None) => {
            if let Some(file) = shot_at(*node) {
                open_menu(&file, *at, at.is_none());
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_many_tiles_as_fit() {
        assert_eq!(across(WINDOW_MIN.0), 3);
        assert_eq!(across(WINDOW.0), 4);
        assert_eq!(across(1920.0), 7);
        assert_eq!(across(10.0), 1);
    }
}
