//! The Apps page (`07` P1): first the look of every app's icon
//! ([`super::apps_looks`]), then the apps the user sees
//! ([`crate::app_list`]) in one list, grouped by where each shows: the desktop, the taskbar, the
//! Start menu and the games the launchers installed. An app shows in each
//! group it is seen in, by the icon it has now. A search field and filter
//! chips (Desktop, Taskbar, Start menu, Games, Changed) narrow the list;
//! each group shows its first rows and "Show all", as "What VANTA changed"
//! does. Under each name, what the app is (and that its icon was
//! changed); an app whose icon cannot be changed is greyed, with the
//! reason there instead.
//!
//! The list is read on a thread and the window built again with it, as
//! "What VANTA changed" is; the search and the chips fill the rows again
//! in place.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack, Tree};
use vanta_ui::text::Style;
use vanta_ui::tokens::widget::RING_SMALL;
use vanta_ui::tokens::{space, Theme, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::field::TextField;
use vanta_ui::widgets::frame::{Card, EmptyState, SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::progress::{Spin, Spinner};
use vanta_ui::widgets::status::FilterChips;
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result as WinResult;

use super::options::{fold, Index};
use super::page::Frame;
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::app_list::{App, Fixed, Folders, Kind as AppKind, Launcher};
use crate::i18n::{arabic, tr, trn};

/// The rows a group shows before "Show all"; a group one longer shows
/// whole (as "What VANTA changed").
const FIRST: usize = 6;

/// An app's icon beside its name, DIPs.
const PICTURE: f32 = 32.0;

/// Between the search with its chips and the first group, and between
/// groups; a group's name stands closer to its card.
const GROUP_GAP: f32 = space::SCALE[6];

/// The chips, in order: the groups', then "Changed".
const CHIPS: [&str; 5] = ["Desktop", "Taskbar", "Start menu", "Games", "Changed"];

/// Where an app shows, a group of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Desktop,
    Taskbar,
    Start,
    Games,
}

impl Group {
    const ALL: [Group; 4] = [Group::Desktop, Group::Taskbar, Group::Start, Group::Games];

    fn title(self) -> &'static str {
        CHIPS[self as usize]
    }

    fn holds(self, app: &App) -> bool {
        match self {
            Group::Desktop => app.seen.desktop,
            Group::Taskbar => app.seen.taskbar,
            Group::Start => app.seen.start,
            Group::Games => matches!(app.kind, AppKind::Game(_)),
        }
    }
}

/// What the search field and the chips leave: the chips on (no group's
/// on: every group; "Changed" on: only apps whose icon was changed) and
/// the words typed, each in the name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Filter {
    chips: [bool; 5],
    query: String,
}

impl Filter {
    fn shows_group(&self, group: Group) -> bool {
        let places = &self.chips[..4];
        !places.contains(&true) || places[group as usize]
    }

    fn shows(&self, app: &App, changed: bool) -> bool {
        if self.chips[4] && !changed {
            return false;
        }
        // As the window's own search compares names: a word typed without
        // its hamza is found.
        let name = fold(&app.name);
        fold(&self.query)
            .split_whitespace()
            .all(|word| name.contains(word))
    }
}

/// The reason an app's icon cannot be changed.
fn reason(fixed: Fixed) -> &'static str {
    match fixed {
        Fixed::ProgramFile => {
            "A program file shows the icon inside it. A shortcut to it can take another icon."
        }
    }
}

/// What kind of app it is, under its name.
fn what(app: &App) -> &'static str {
    let internet = app.shortcuts.first().is_some_and(|s| {
        s.path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("url"))
    });
    match app.kind {
        AppKind::Program => "Program",
        AppKind::Packaged => "Store app",
        AppKind::Link if internet => "Internet shortcut",
        AppKind::Link => "Shortcut to a file or folder",
        AppKind::Game(Launcher::Steam) => "Steam game",
        AppKind::Game(Launcher::Epic) => "Epic Games game",
        AppKind::Desktop => "Desktop icon",
    }
}

/// An app as the page shows it.
struct Item {
    app: App,
    /// Its shortcuts point at an icon VANTA made.
    changed: bool,
    icon: Option<Rc<Pixels>>,
}

impl Item {
    /// Under its name, in the UI's language: why its icon cannot change,
    /// else what it is, and that its icon was changed. A packaged app's
    /// look shows on the VANTA bar, not on Windows' taskbar (`07` P1.7):
    /// with the bar off, a changed one says so.
    fn caption(&self) -> String {
        if let Some(f) = self.app.fixed {
            return tr(reason(f)).to_owned();
        }
        let mut parts = vec![tr(what(&self.app))];
        if self.changed {
            parts.push(tr("Its icon was changed"));
            if self.app.kind == AppKind::Packaged && !super::bar::on() {
                parts.push(tr("Windows' taskbar keeps its own icon"));
            }
        }
        parts.join(" · ")
    }
}

#[derive(Default)]
struct State {
    /// The apps; none until read.
    found: Option<Rc<Vec<Item>>>,
    busy: bool,
    /// The list being read is of before a change: read again when it comes.
    old: bool,
    filter: Filter,
    /// The groups shown whole.
    whole: [bool; 4],
    rebuild: Option<Rc<dyn Fn()>>,
    /// The folders read in place of this PC's ([`read_from`]).
    folders: Option<Folders>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// A new settings window: the apps are read afresh, the search and the
/// chips cleared, each group folded again.
pub fn fresh() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.found = None;
        s.old = s.busy;
        s.filter = Filter::default();
        s.whole = [false; 4];
    });
}

/// From now on the apps are read from `folders` in place of this PC's
/// (none: this PC's again): tests, and the gate's pictures, which show
/// only test shortcuts in a temporary folder (`07` P1).
pub fn read_from(folders: Option<Folders>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.folders = folders;
        s.found = None;
        s.old = s.busy;
    });
}

/// How large the listed apps' own icons look (their median visual size,
/// `icon_art::edit::visual_size`); `None` before they are read.
pub(super) fn listed_size() -> Option<f32> {
    let icons: Vec<crate::icon_art::Canvas> = STATE.with(|s| {
        s.borrow()
            .found
            .as_deref()
            .into_iter()
            .flatten()
            .filter_map(|i| i.icon.as_ref())
            .filter_map(|p| {
                crate::icon_art::Canvas::from_bgra8_premultiplied(p.width, p.height, &p.bgra)
            })
            .collect()
    });
    crate::icon_art::edit::median_size(&icons)
}

/// The apps whose icon can change, in the list's order, each with its
/// icon as the list shows it; none before they are read.
pub(super) fn listed() -> Vec<(App, Option<Rc<Pixels>>)> {
    STATE.with(|s| {
        s.borrow()
            .found
            .as_deref()
            .into_iter()
            .flatten()
            .filter(|i| i.app.fixed.is_none())
            .map(|i| (i.app.clone(), i.icon.clone()))
            .collect()
    })
}

/// The apps are read from test shortcuts ([`read_from`]).
pub(super) fn reads_test_folders() -> bool {
    STATE.with(|s| s.borrow().folders.is_some())
}

/// The apps are read again (their icons changed) when the page is built
/// next, and their icons on the VANTA bar at once.
pub(super) fn read_again() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.found = None;
        s.old = s.busy;
    });
    super::bar_apps::read_again();
}

/// Whether the apps are being read, or are still to be: the page is made
/// again when they come (tests).
pub fn reading() -> bool {
    STATE.with(|s| {
        let s = s.borrow();
        s.busy || s.found.is_none()
    })
}

/// The settings window gives what builds it again with the list as it is.
pub fn on_rebuild(f: impl Fn() + 'static) {
    STATE.with(|s| s.borrow_mut().rebuild = Some(Rc::new(f)));
}

/// The window built again with the list as it is.
pub(super) fn rebuild() {
    let hook = STATE.with(|s| s.borrow().rebuild.clone());
    if let Some(f) = hook {
        f();
    }
}

/// The window built again once the input it is handling is done.
fn rebuild_later(ui: &Weak<Ui>) {
    if let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) {
        poster.post(rebuild);
    }
}

/// The app's icon as Windows shows it at `px` pixels, from its frame for
/// that size (as Explorer draws it: some programs' largest frame holds a
/// small picture); Windows' generic program icon when it has none. Off
/// the UI thread, with COM.
fn icon_of(app: &App, px: u32, light: bool) -> Option<Pixels> {
    let icon = crate::app_list::icon_source(app)
        .and_then(|s| vanta_shell::icons::load_icon(&s, px, light).ok())
        .or_else(|| vanta_shell::icons::generic_app_icon(px))?;
    Some(Pixels {
        width: icon.width,
        height: icon.height,
        bgra: icon.bgra,
    })
}

/// Reads the apps and their icons on a thread, then builds the window
/// again with them.
fn start(ui: &Weak<Ui>, px: u32, light: bool) {
    if STATE.with(|s| s.borrow().busy) {
        return;
    }
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    let folders = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = true;
        s.folders.clone()
    });
    let started = std::thread::Builder::new()
        .name("vanta-apps".into())
        .spawn(move || {
            let _com = crate::desktop_icons::Com::new();
            let folders = folders.unwrap_or_else(Folders::this_pc);
            let apps = crate::app_list::scan(&folders);
            let looks = super::bar_looks::made_looks();
            let found: Vec<(App, bool, Option<Pixels>)> = apps
                .into_iter()
                .map(|app| {
                    let changed = looks.contains_key(&app.id.to_lowercase());
                    let icon = icon_of(&app, px, light);
                    (app, changed, icon)
                })
                .collect();
            poster.post(move || deliver(found));
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().busy = false);
        crate::log::error("apps", &e);
    }
}

fn deliver(found: Vec<(App, bool, Option<Pixels>)>) {
    let items = found
        .into_iter()
        .map(|(app, changed, icon)| Item {
            app,
            changed,
            icon: icon.map(Rc::new),
        })
        .collect();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = false;
        // Changed while it was read: the window built again reads anew.
        if !std::mem::take(&mut s.old) {
            s.found = Some(Rc::new(items));
        }
    });
    rebuild();
}

/// A row of a group: what it shows changes with the search, so it knows
/// which app that is now (by its place in the list).
struct Row {
    row: SettingRow,
    picture: Picture,
    at: Rc<Cell<usize>>,
}

impl Row {
    /// Shows the app at `i` of `items`, whose editor it opens from now on.
    fn fill(&self, items: &[Item], i: usize) -> WinResult<()> {
        let item = &items[i];
        let able = item.app.fixed.is_none();
        self.at.set(i);
        self.row.set_text(&item.app.name, Some(&item.caption()))?;
        self.picture.set_pixels(item.icon.clone())?;
        self.picture.set_dimmed(!able)?;
        self.row.set_leads(able)?;
        self.row.set_enabled(able)
    }
}

/// A group as built: its title and card in `holder`, the card's rows
/// (filled again as the filter changes) and the row saying how many more.
struct Built {
    group: Group,
    holder: NodeId,
    card: SettingGroup,
    rows: Vec<Row>,
    more: Option<(SettingRow, Button)>,
    /// The apps it holds, by index in the list.
    members: Vec<usize>,
}

/// The page's options, for the settings window.
pub fn content() -> Content {
    Rc::new(|b, frames: &Making, index: &mut Index<Spot>| {
        let page = pages::apps();
        match frames.get(page) {
            Some(frame) => build(b, frame, page, index),
            None => Ok(()),
        }
    })
}

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> WinResult<()> {
    let cx = Rc::clone(b.cx());
    let ui = Rc::downgrade(&cx.ui);
    let (found, filter, whole) = STATE.with(|s| {
        let s = s.borrow();
        (s.found.clone(), s.filter.clone(), s.whole)
    });
    if found.is_none() {
        let px = (PICTURE * cx.scale).round() as u32;
        start(&ui, px, cx.theme == Theme::Light);
    }
    // The look of every app's icon first (`07` P1.6).
    super::apps_looks::build(b, frame, page, index)?;
    // One app's editor, while it is open (`07` P1.3), and the shapes
    // suggested for all (`07` P1.8).
    super::apps_editor::build(b)?;
    super::apps_suggest::build(b)?;
    // The title, the search and the chips together; the groups under
    // them as far from them as from each other.
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(GROUP_GAP)),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let head = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(column, head);
    let title = Label::new(&cx, b.tree(), tr("Your apps"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(head, title.node());
    b.still(title);
    let search = TextField::search(&cx, b.tree(), tr("Search apps"), tr("Search apps"))?;
    search.set_text(&filter.query)?;
    b.tree().append(head, search.node());
    let labels: Vec<&str> = CHIPS.iter().map(|c| tr(c)).collect();
    let chips = FilterChips::new(&cx, b.tree(), tr("Show"), &labels, &filter.chips)?;
    b.tree().append(head, chips.node());
    index.add(
        "Your apps",
        arabic("Your apps"),
        ("Apps", arabic("Apps")),
        Spot {
            page,
            row: search.node(),
            scroll: Some(frame.scroll().clone()),
            control: Some(search.node()),
        },
    );

    let Some(items) = found else {
        // A spinner at its end once the wait has lasted 400 ms (`02` §7).
        let spinner = Spinner::new(
            &cx,
            b.tree(),
            tr("Looking for your apps…"),
            Spin::Arcs,
            RING_SMALL,
        )?;
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Looking for your apps…"),
            None,
            Trailing::Control(spinner.node()),
        )?;
        spinner.start()?;
        let group = SettingGroup::new(&cx, b.tree(), tr("Your apps"), vec![row])?;
        b.tree().append(column, group.node());
        b.live(group);
        b.live(spinner);
        b.live(search);
        b.live(chips);
        return Ok(());
    };

    let list = b.tree().add(
        Kind::Stack(Stack::column().gap(GROUP_GAP)),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(column, list);
    let mut built = Vec::new();
    for group in Group::ALL {
        let members: Vec<usize> = (0..items.len())
            .filter(|&i| group.holds(&items[i].app))
            .collect();
        if members.is_empty() {
            continue;
        }
        let shown = if whole[group as usize] || members.len() <= FIRST + 1 {
            members.len()
        } else {
            FIRST
        };
        let holder = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[2])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(list, holder);
        let name = Label::new(
            &cx,
            b.tree(),
            tr(group.title()),
            Style::BODY_STRONG,
            TEXT_PRIMARY,
        )
        .heading();
        b.tree().append(holder, name.node());
        b.still(name);
        let mut rows = Vec::new();
        let mut cards = Vec::new();
        for &i in members.iter().take(shown) {
            let item = &items[i];
            let picture = Picture::new(&cx, b.tree(), PICTURE);
            let row = SettingRow::new(
                &cx,
                b.tree(),
                None,
                &item.app.name,
                Some(&item.caption()),
                Trailing::Chevron,
            )?
            .lead(b.tree(), &picture);
            // An app whose icon can change leads to its editor (P1.3): the
            // app the row shows when it is clicked.
            let at = Rc::new(Cell::new(i));
            row.on_invoke({
                let (at, items, ui) = (Rc::clone(&at), Rc::clone(&items), ui.clone());
                move || {
                    let item = items.get(at.get());
                    if let Some(item) = item.filter(|i| i.app.fixed.is_none()) {
                        super::apps_editor::open(&item.app, &ui);
                    }
                }
            });
            let made = Row { row, picture, at };
            made.fill(&items, i)?;
            cards.push(made.row.clone());
            rows.push(made);
        }
        let more = if shown < members.len() {
            let rest = members.len() - shown;
            let words = trn("{} more apps", rest as u64, &[&rest]);
            let show =
                Button::new(&cx, b.tree(), tr("Show all"), Variant::Secondary)?.describe(&words);
            // Its words where the apps' names start.
            let room = Picture::new(&cx, b.tree(), PICTURE);
            let row = SettingRow::new(
                &cx,
                b.tree(),
                None,
                &words,
                None,
                Trailing::Control(show.node()),
            )?
            .lead(b.tree(), &room);
            let open = {
                let ui = ui.clone();
                move || {
                    STATE.with(|s| s.borrow_mut().whole[group as usize] = true);
                    rebuild_later(&ui);
                }
            };
            show.on_invoke(open.clone());
            row.on_invoke(open);
            b.live(show.clone());
            cards.push(row.clone());
            Some((row, show))
        } else {
            None
        };
        let card = SettingGroup::new(&cx, b.tree(), tr(group.title()), cards)?;
        b.tree().append(holder, card.node());
        b.live(card.clone());
        built.push(Built {
            group,
            holder,
            card,
            rows,
            more,
            members,
        });
    }

    let empty = EmptyState::new(
        &cx,
        b.tree(),
        Icon::Search,
        tr("No app matches."),
        tr("Show every app"),
    )?;
    // In a card, as the pages' other empty states.
    let card = Card::new(&cx, b.tree(), 0.0)?;
    let props = b.tree().props(card.node());
    b.tree().set_props(
        card.node(),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    b.tree().append(card.content(), empty.node());
    let empty_node = card.node();
    b.tree().append(list, empty_node);
    b.still(card);
    b.live(empty.clone());
    let built = Rc::new(built);
    let search_box = search.clone();
    let chips_row = chips.clone();
    let apply = {
        let (cx, built, items) = (Rc::clone(&cx), Rc::clone(&built), Rc::clone(&items));
        Rc::new(move || {
            let filter = STATE.with(|s| s.borrow().filter.clone());
            let (built, items) = (Rc::clone(&built), Rc::clone(&items));
            cx.change_tree(move |tree| {
                if let Err(e) = show(tree, &built, &items, &filter, list, empty_node) {
                    crate::log::error("apps", &e);
                }
            });
        })
    };
    {
        let apply = Rc::clone(&apply);
        search.on_change(move |text| {
            STATE.with(|s| s.borrow_mut().filter.query = text);
            apply();
        });
    }
    {
        let apply = Rc::clone(&apply);
        chips.on_change(move |on| {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                for (i, v) in on.into_iter().enumerate().take(5) {
                    s.filter.chips[i] = v;
                }
            });
            apply();
        });
    }
    {
        let apply = Rc::clone(&apply);
        empty.action().on_invoke(move || {
            STATE.with(|s| s.borrow_mut().filter = Filter::default());
            let cleared = search_box.set_text("").and_then(|()| {
                chips_row
                    .chips()
                    .iter()
                    .try_for_each(|chip| chip.set_on(false))
            });
            if let Err(e) = cleared {
                crate::log::error("apps", &e);
            }
            apply();
        });
    }
    b.live(search);
    b.live(chips);
    // What is done for every app at once, after them (0.1.0's).
    super::apps_packs::group(b, column)?;
    show(b.tree(), &built, &items, &filter, list, empty_node)
}

/// Fills the groups' rows with the apps `filter` leaves, each group out of
/// the list while it shows none, and the empty state in it while none
/// shows anything.
fn show(
    tree: &mut Tree,
    built: &[Built],
    items: &[Item],
    filter: &Filter,
    list: NodeId,
    empty: NodeId,
) -> WinResult<()> {
    let mut at = 0;
    for g in built {
        let matched: Vec<usize> = if filter.shows_group(g.group) {
            g.members
                .iter()
                .copied()
                .filter(|&i| filter.shows(&items[i].app, items[i].changed))
                .collect()
        } else {
            Vec::new()
        };
        let attached = tree.parent(g.holder) == Some(list);
        if matched.is_empty() {
            if attached {
                tree.detach(g.holder);
            }
            continue;
        }
        if !attached {
            tree.insert(list, at, g.holder);
        }
        at += 1;
        let shown = matched.len().min(g.rows.len());
        for (row, &i) in g.rows.iter().zip(&matched) {
            row.fill(items, i)?;
        }
        let rest = matched.len() - shown;
        let mut count = shown;
        if let (Some((more, button)), true) = (&g.more, rest > 0) {
            let words = trn("{} more apps", rest as u64, &[&rest]);
            more.set_text(&words, None)?;
            button.set_description(&words);
            count += 1;
        }
        g.card.show_first(tree, count)?;
    }
    let none = at == 0;
    let attached = tree.parent(empty) == Some(list);
    if none && !attached {
        tree.append(list, empty);
    } else if !none && attached {
        tree.detach(empty);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_list::Seen;

    fn app(name: &str, seen: Seen, kind: AppKind) -> App {
        App {
            id: name.to_lowercase(),
            name: name.to_owned(),
            kind,
            seen,
            shortcuts: Vec::new(),
            program: None,
            launch: None,
            fixed: None,
        }
    }

    #[test]
    fn an_app_is_in_each_group_it_is_seen_in() {
        let both = app(
            "Notes",
            Seen {
                desktop: true,
                start: true,
                ..Seen::default()
            },
            AppKind::Program,
        );
        let holds: Vec<Group> = Group::ALL.into_iter().filter(|g| g.holds(&both)).collect();
        assert_eq!(holds, [Group::Desktop, Group::Start]);
        let game = app("Dota 2", Seen::default(), AppKind::Game(Launcher::Steam));
        let holds: Vec<Group> = Group::ALL.into_iter().filter(|g| g.holds(&game)).collect();
        assert_eq!(holds, [Group::Games]);
    }

    #[test]
    fn the_chips_choose_the_groups_and_changed_apps() {
        let open = Filter::default();
        assert!(Group::ALL.into_iter().all(|g| open.shows_group(g)));
        let taskbar = Filter {
            chips: [false, true, false, false, false],
            query: String::new(),
        };
        assert!(taskbar.shows_group(Group::Taskbar));
        assert!(!taskbar.shows_group(Group::Desktop));
        let changed = Filter {
            chips: [false, false, false, false, true],
            query: String::new(),
        };
        let notes = app("Notes", Seen::default(), AppKind::Program);
        assert!(Group::ALL.into_iter().all(|g| changed.shows_group(g)));
        assert!(changed.shows(&notes, true));
        assert!(!changed.shows(&notes, false));
    }

    #[test]
    fn each_word_searched_is_in_the_name() {
        let chrome = app("Google Chrome", Seen::default(), AppKind::Program);
        let search = |query: &str| Filter {
            query: query.to_owned(),
            ..Filter::default()
        };
        assert!(search("").shows(&chrome, false));
        assert!(search("chrome").shows(&chrome, false));
        assert!(search(" CHROME  goo ").shows(&chrome, false));
        assert!(!search("chrome edge").shows(&chrome, false));
        let arabic = app("الحاسبة", Seen::default(), AppKind::Packaged);
        assert!(search("حاسبة").shows(&arabic, false));
        // The letters Arabic writers swap count as one.
        let own = app("إعدادات الشاشة", Seen::default(), AppKind::Packaged);
        assert!(search("اعدادات").shows(&own, false));
        assert!(search("الشاشه").shows(&own, false));
    }

    #[test]
    fn an_app_that_cannot_change_says_why() {
        let mut item = Item {
            app: app("Tool", Seen::default(), AppKind::Program),
            changed: true,
            icon: None,
        };
        assert_eq!(item.caption(), "Program · Its icon was changed");
        item.app.fixed = Some(Fixed::ProgramFile);
        assert_eq!(item.caption(), reason(Fixed::ProgramFile));
        item.changed = false;
        item.app.fixed = None;
        assert_eq!(item.caption(), "Program");
        // Windows' taskbar draws a packaged app's own icon; the VANTA bar
        // (off here) would draw its look.
        item.app.kind = AppKind::Packaged;
        assert_eq!(item.caption(), "Store app");
        item.changed = true;
        assert_eq!(
            item.caption(),
            "Store app · Its icon was changed · Windows' taskbar keeps its own icon"
        );
    }

    #[test]
    fn a_shortcut_says_whether_it_opens_an_address() {
        let mut link = app("News", Seen::default(), AppKind::Link);
        link.shortcuts.push(crate::app_list::Shortcut {
            path: r"C:\Users\Public\Desktop\News.URL".into(),
            place: crate::app_list::Place::Desktop,
            shared: true,
        });
        assert_eq!(what(&link), "Internet shortcut");
        link.shortcuts[0].path = r"C:\Users\Public\Desktop\Notes.lnk".into();
        assert_eq!(what(&link), "Shortcut to a file or folder");
    }

    #[test]
    fn an_app_s_icon_comes_from_what_shows_it() {
        let mut desk = app("Recycle Bin", Seen::default(), AppKind::Desktop);
        desk.id = "desktop:{645FF040-5081-101B-9F08-00AA002F954E}".to_owned();
        assert_eq!(
            crate::app_list::icon_source(&desk).as_deref(),
            Some("::{645FF040-5081-101B-9F08-00AA002F954E}")
        );
        let mut store = app("Photos", Seen::default(), AppKind::Packaged);
        store.id = r"shell:AppsFolder\Microsoft.Windows.Photos_8wekyb3d8bbwe!App".to_owned();
        assert_eq!(crate::app_list::icon_source(&store), Some(store.id.clone()));
        store.shortcuts.push(crate::app_list::Shortcut {
            path: r"C:\Users\Public\Desktop\Photos.lnk".into(),
            place: crate::app_list::Place::Desktop,
            shared: true,
        });
        assert_eq!(
            crate::app_list::icon_source(&store).as_deref(),
            Some(r"C:\Users\Public\Desktop\Photos.lnk")
        );
    }
}
