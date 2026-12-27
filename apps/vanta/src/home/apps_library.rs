//! The editor's Library (`07` P1.5): shapes of the icon library
//! ([`crate::iconify`]) found by name, in a virtual grid that fills at once
//! from the names carried in the app ([`crate::icon_index`]); the library
//! itself is asked once typing rests, and what only it found is added
//! after. The shapes are fetched in batches, kept on this PC and drawn off
//! the UI thread ([`crate::icon_loader`]).
//!
//! As 0.1.0's, the search starts with the app's whole name and, while
//! nothing is found, tries it shorter (`iconify::steps`: "Discord Canary"
//! → "discord"); what the user types is searched as typed. The library is
//! asked only while this pane is open, which the user opened (`08`: no
//! network call without a feature the user turned to). The names and the
//! loader go when the editor closes.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use image::RgbaImage;
use vanta_ui::icon::Icon;
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{Align, Kind, NodeId, Props, Size, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style as Type;
use vanta_ui::tokens::{radius, space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::field::TextField;
use vanta_ui::widgets::frame::{EmptyState, Tile};
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::list::VirtualList;
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::progress::Skeleton;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::tip::Tips;
use vanta_ui::widgets::{Access, Pin, Widget};
use vanta_ui::window::Window;
use windows::core::Result;

use crate::i18n::{tr, trn};
use crate::icon_index::{self, Index};
use crate::icon_loader::{Loader, Want};
use crate::iconify::{self, Failed, Hit};

/// Results to a line (0.1.0's), the gap between them and the shape in
/// each, DIP: the cells fill the sheet's width ([`cell`]).
const COLUMNS: f32 = 5.0;
const GAP: f32 = space::SCALE[2];
const THUMB: f32 = 32.0;
/// The block that breathes while a shape comes.
const WAITING: f32 = 28.0;
/// How long typing must rest before the library is asked (0.1.0's).
const REST: Duration = Duration::from_millis(300);
/// Results the names carried in the app give for one search (0.1.0's).
const LOCAL: usize = 120;
/// Shapes kept drawn at most (0.1.0's 600 pictures): past it, only those
/// shown stay.
const MOST_DRAWN: usize = 600;

/// A result's cell, DIP: five fill the sheet's width, less the room the
/// grid keeps at its edges for focus rings.
fn cell() -> f32 {
    let width = super::apps_editor::apps_editor_width() - 2.0 * space::SCALE[1];
    ((width - (COLUMNS - 1.0) * GAP) / COLUMNS).floor()
}

/// Where the search is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Search {
    /// Nothing to search.
    Idle,
    /// Nothing found yet; the library is asked.
    Waiting,
    /// The hits are what was found.
    Found,
    /// Nothing here and the library answered with nothing usable.
    Failed(Failed),
}

/// A shape's picture: on its way, here, or not to be had.
enum Svg {
    Loading,
    Ready(Arc<String>),
    Failed,
}

/// The library's search while the editor is open.
struct Library {
    /// The app's name.
    name: String,
    /// What the field holds: the app's name until the user types.
    query: String,
    /// The words are still the app's name, not the user's.
    auto: bool,
    /// The app's name as searched, widest first.
    steps: Vec<String>,
    /// Which of the steps the results are for.
    step: usize,
    /// The words the results shown (or awaited) are for.
    asked: Option<String>,
    /// The words the library itself was last asked.
    remote_asked: Option<String>,
    search: Search,
    /// What the names carried in the app found for `asked`.
    local: Vec<Hit>,
    /// What the grid shows.
    hits: Vec<Hit>,
    /// The names carried in the app, once read.
    index: Option<Arc<Index>>,
    reading: bool,
    /// Library searches on their way.
    asking: u32,
    /// The library's last answer, and the words it was for.
    answer: Option<(String, Vec<Hit>)>,
    /// Typed since the library was asked: which rest is the last.
    typed: u64,
    svgs: HashMap<String, Svg>,
    /// Each shape drawn `side` pixels: white when it takes a colour.
    thumbs: HashMap<String, RgbaImage>,
    /// The same, as shown in `ink`.
    tinted: HashMap<String, Rc<Pixels>>,
    ink: [u8; 3],
    side: u32,
    loader: Option<Loader>,
    /// Shapes asked for by the cells filled since the last batch.
    wanted: Vec<Want>,
    batching: bool,
    /// A shape chosen before it came.
    pending: Option<String>,
    /// The shape the app wears from here.
    chosen: Option<String>,
}

impl Library {
    fn new(name: &str, chosen: Option<String>) -> Library {
        Library {
            name: name.trim().to_owned(),
            query: name.trim().to_owned(),
            auto: true,
            steps: iconify::steps(name),
            step: 0,
            asked: None,
            remote_asked: None,
            search: Search::Idle,
            local: Vec::new(),
            hits: Vec::new(),
            index: None,
            reading: false,
            asking: 0,
            answer: None,
            typed: 0,
            svgs: HashMap::new(),
            thumbs: HashMap::new(),
            tinted: HashMap::new(),
            ink: [0, 0, 0],
            side: 0,
            loader: None,
            wanted: Vec::new(),
            batching: false,
            pending: None,
            chosen,
        }
    }

    /// The words searched now: the step of the app's name being tried, or
    /// what the user typed.
    fn words(&self) -> String {
        if self.auto {
            self.steps.get(self.step).cloned().unwrap_or_default()
        } else {
            iconify::tidy(&self.query)
        }
    }

    /// What the count line says.
    fn count_text(&self) -> String {
        match self.search {
            Search::Waiting => tr("Searching…").to_owned(),
            Search::Found if !self.hits.is_empty() => {
                let n = self.hits.len() as u64;
                if self.auto && self.step > 0 {
                    // The whole name found nothing: say what they are for.
                    let words = self.words();
                    trn("{} shapes for “{}”", n, &[&n, &words])
                } else {
                    trn("{} shapes", n, &[&n])
                }
            }
            _ => String::new(),
        }
    }

    /// Which message shows in place of the grid, if any.
    fn message(&self) -> Option<Message> {
        match self.search {
            Search::Idle => Some(Message::Idle),
            Search::Waiting => None,
            Search::Found if self.hits.is_empty() => Some(Message::Nothing),
            Search::Found => None,
            Search::Failed(_) if !iconify::on() => Some(Message::Off),
            Search::Failed(Failed::Offline) => Some(Message::Offline),
            Search::Failed(Failed::Unreadable) => Some(Message::Unreadable),
        }
    }
}

/// What shows in place of the grid when it has nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Message {
    Idle,
    Nothing,
    Offline,
    Unreadable,
    /// The library is turned off in About.
    Off,
}

/// Each message: what it is about, what it says, and what its action does
/// (`02` EmptyState: one sentence, one action).
const MESSAGES: [(Message, Icon, &str, &str); 5] = [
    (
        Message::Idle,
        Icon::Search,
        "Type a name to find shapes for this app.",
        "Search its name",
    ),
    (
        Message::Nothing,
        Icon::Search,
        "No shapes with that name. Try another word.",
        "Search its name",
    ),
    (
        Message::Offline,
        Icon::GlobeOff,
        "The icon library can't be reached right now. The shapes you already chose keep working.",
        "Try again",
    ),
    (
        Message::Unreadable,
        Icon::TriangleExclamationPoint,
        "The icon library answered with something unexpected. Try again in a moment.",
        "Try again",
    ),
    (
        Message::Off,
        Icon::GlobeOff,
        "The icon library is turned off, so VANTA does not look for shapes.",
        "Turn it on",
    ),
];

/// A result: a small tile holding the shape, a block that breathes until
/// it comes.
#[derive(Clone)]
pub struct ShapeCell {
    tile: Tile,
    waiting: Skeleton,
    picture: Picture,
    /// The result it shows.
    at: Rc<Cell<Option<usize>>>,
}

impl ShapeCell {
    fn new(cx: &Rc<vanta_ui::widgets::Context>, tree: &mut Tree) -> Result<Self> {
        let tile = Tile::new(cx, tree, "", 0.0)?
            .inset(tree, (cell() - THUMB) / 2.0)
            .rounded(radius::SM);
        let middle = Props {
            align: Some((Align::Center, Align::Center)),
            ..Props::default()
        };
        let holder = tree.add(Kind::Overlay, Props::flex(1.0));
        tree.append(tile.content(), holder);
        let waiting = Skeleton::new(cx, tree, Size::new(WAITING, WAITING), radius::SM)?;
        tree.set_props(waiting.node(), middle);
        tree.append(holder, waiting.node());
        let picture = Picture::new(cx, tree, THUMB);
        tree.set_props(picture.node(), middle);
        tree.append(holder, picture.node());
        let at = Rc::new(Cell::new(None));
        let shows = Rc::clone(&at);
        tile.on_invoke(move || {
            if let Some(i) = shows.get() {
                choose(i);
            }
        });
        Ok(Self {
            tile,
            waiting,
            picture,
            at,
        })
    }

    /// Its tile (tests).
    #[must_use]
    pub fn tile(&self) -> &Tile {
        &self.tile
    }

    /// Whether it shows its shape (tests).
    #[must_use]
    pub fn drawn(&self) -> bool {
        self.picture.pixels().is_some()
    }
}

impl Widget for ShapeCell {
    fn node(&self) -> NodeId {
        self.tile.node()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        self.tile.show(tree, scene)?;
        self.waiting.show(tree, scene)?;
        self.picture.show(tree, scene)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.tile.place(tree)?;
        self.waiting.place(tree)?;
        self.picture.place(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        self.tile.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        self.tile.input(window, event)
    }

    fn access(&self, out: &mut Vec<Access>) {
        self.tile.access(out);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.tile.pin(pin)
    }
}

/// The pane as shown.
struct Shown {
    field: TextField,
    count: Value,
    grid: VirtualList<ShapeCell>,
    /// Where a message shows in place of the grid, and each message.
    place: NodeId,
    messages: Vec<(Message, NodeId)>,
    cx: Rc<vanta_ui::widgets::Context>,
    tips: Tips,
}

thread_local! {
    static STATE: RefCell<Option<Library>> = const { RefCell::new(None) };
    static SHOWN: RefCell<Weak<Shown>> = RefCell::default();
}

fn shown() -> Option<Rc<Shown>> {
    SHOWN.with(|s| s.borrow().upgrade())
}

fn with<T>(f: impl FnOnce(&mut Library) -> T) -> Option<T> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}

/// The editor opened for the app called `name`, wearing the library's
/// shape `chosen` if any.
pub(super) fn open(name: &str, chosen: Option<String>) {
    STATE.with(|s| *s.borrow_mut() = Some(Library::new(name, chosen)));
}

/// The shape chosen that has not come yet.
pub(super) fn awaited() -> Option<crate::iconify::Hit> {
    with(|l| {
        let id = l.pending.as_ref()?;
        l.hits.iter().find(|h| h.id == *id).cloned()
    })
    .flatten()
}

/// The editor closed: the names and the loader go.
pub(super) fn close() {
    STATE.with(|s| *s.borrow_mut() = None);
    SHOWN.with(|s| *s.borrow_mut() = Weak::new());
}

/// The app wears `id` from now on (none: no shape of the library).
pub(super) fn set_chosen(id: Option<String>) {
    with(|l| l.chosen = id);
    if let Some(s) = shown() {
        let _ = s.grid.refill();
    }
}

/// The shapes shown, by id, in order (tests).
#[must_use]
pub fn shapes() -> Vec<String> {
    with(|l| l.hits.iter().map(|h| h.id.clone()).collect()).unwrap_or_default()
}

/// What the line over the grid says, and the message in place of the grid
/// (tests).
#[must_use]
pub fn said() -> (String, Option<String>) {
    with(|l| {
        let message = l
            .message()
            .and_then(|m| MESSAGES.iter().find(|(k, ..)| *k == m))
            .map(|(_, _, t, _)| tr(t).to_owned());
        (l.count_text(), message)
    })
    .unwrap_or_default()
}

/// The search field (tests).
#[must_use]
pub fn field() -> Option<TextField> {
    shown().map(|s| s.field.clone())
}

/// The grid (tests).
#[must_use]
pub fn grid() -> Option<VirtualList<ShapeCell>> {
    shown().map(|s| s.grid.clone())
}

/// Something is on its way: the names, a search, a shape (tests).
#[must_use]
pub fn busy() -> bool {
    with(|l| {
        l.reading
            || l.asking > 0
            || l.batching
            || !l.wanted.is_empty()
            || l.svgs.values().any(|s| matches!(s, Svg::Loading))
    })
    .unwrap_or(false)
}

/// Builds the pane in `content`: the search field, the count, the grid
/// filling what is left, the note on where the shapes come from. Gives the
/// grid's scroll view.
pub(super) fn build(b: &mut Builder, content: NodeId) -> Result<ScrollView> {
    let cx = Rc::clone(b.cx());
    let ink = {
        let c = cx.colour(TEXT_PRIMARY);
        [c.r, c.g, c.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    };
    let side = (THUMB * cx.scale).round().max(1.0) as u32;
    let poster = cx.ui.poster().ok();
    with(|l| {
        if l.ink != ink {
            l.ink = ink;
            l.tinted.clear();
        }
        if l.side != side || l.loader.is_none() {
            // Drawn again at this size (a screen of another scale).
            l.side = side;
            l.thumbs.clear();
            l.tinted.clear();
            l.svgs.retain(|_, s| !matches!(s, Svg::Loading));
            l.loader = poster.clone().map(|p| {
                let waking = Arc::new(AtomicBool::new(false));
                Loader::new(side, move || {
                    if !waking.swap(true, Ordering::AcqRel) {
                        let waking = Arc::clone(&waking);
                        p.post(move || {
                            waking.store(false, Ordering::Release);
                            arrived();
                        });
                    }
                })
            });
        }
    });
    // What the names already read find, before anything shows.
    search();
    let (query, count) = with(|l| (l.query.clone(), l.hits.len())).unwrap_or_default();

    let field = TextField::search(
        &cx,
        b.tree(),
        tr("Search shapes"),
        tr("Search shapes, in English"),
    )?;
    field.set_text(&query)?;
    b.tree().set_props(
        field.node(),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(content, field.node());
    field.on_change(|text| {
        let changed = with(|l| {
            if l.query == text {
                return false;
            }
            l.query = text;
            l.auto = false;
            l.typed += 1;
            true
        })
        .unwrap_or(false);
        if changed {
            search();
        }
    });
    b.live(field.clone());

    let count_line = Value::new(&cx, b.tree(), "", Type::CAPTION, TEXT_SECONDARY).status();
    b.tree().append(content, count_line.node());
    b.still(count_line.clone());

    // The grid, and over it the message when it has nothing.
    let place = b.tree().add(Kind::Overlay, Props::flex(1.0));
    b.tree().append(content, place);
    let tips = b.tips().clone();
    let make_cx = Rc::clone(&cx);
    let grid = VirtualList::grid(
        &cx,
        b.tree(),
        tr("Shapes"),
        Size::new(cell(), cell()),
        GAP,
        count,
        move |tree| ShapeCell::new(&make_cx, tree),
        |cell: &ShapeCell, i| fill(cell, i),
    )?;
    b.tree().append(place, grid.node());
    let mut messages = Vec::new();
    for (m, icon, text, action) in MESSAGES {
        let empty = EmptyState::new(&cx, b.tree(), icon, tr(text), tr(action))?;
        let node = empty.node();
        b.tree().set_props(
            node,
            Props {
                align: Some((Align::Center, Align::Center)),
                ..Props::default()
            },
        );
        empty.action().on_invoke(move || match m {
            Message::Idle | Message::Nothing => search_name(),
            Message::Offline | Message::Unreadable => again(),
            Message::Off => {
                iconify::turn(true);
                super::general_about::follow();
                again();
            }
        });
        b.live(empty);
        messages.push((m, node));
    }
    // The message as the search stands, in its place from the start.
    if let Some(m) = with(|l| l.message()).flatten() {
        if let Some((_, n)) = messages.iter().find(|(k, _)| *k == m) {
            b.tree().append(place, *n);
        }
    }
    b.live(grid.clone());

    let note = Label::new(
        &cx,
        b.tree(),
        tr("Shapes from Iconify's open collections (MIT, Apache 2.0, CC0, ISC, CC BY). A shape you choose is kept on this PC."),
        Type::CAPTION,
        TEXT_SECONDARY,
    );
    b.tree().append(content, note.node());
    b.still(note);

    let shown = Rc::new(Shown {
        field,
        count: count_line,
        grid,
        place,
        messages,
        cx,
        tips,
    });
    b.keep(Rc::clone(&shown) as Rc<dyn std::any::Any>);
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&shown));
    // The names are read (once), and the library asked; the shape worn
    // shows where it is among them.
    show_state(&shown);
    if let Some(i) = with(|l| {
        let chosen = l.chosen.as_ref()?;
        l.hits.iter().position(|h| &h.id == chosen)
    })
    .flatten()
    {
        shown.grid.bring_into_view(i, false);
    }
    read_names();
    ask_soon();
    Ok(shown.grid.view().clone())
}

/// The result `i` in `cell`: its name, its shape when it is here (asked for
/// when not), chosen or not.
fn fill(cell: &ShapeCell, i: usize) -> Result<()> {
    cell.at.set(Some(i));
    let got = with(|l| {
        let hit = l.hits.get(i)?.clone();
        let pixels = tinted(l, &hit);
        if pixels.is_none() && !l.svgs.contains_key(&hit.id) {
            l.svgs.insert(hit.id.clone(), Svg::Loading);
            l.wanted.push((hit.id.clone(), hit.palette));
            if !l.batching {
                l.batching = true;
                let started = shown().map(|s| s.cx.ui.after(Duration::ZERO, batch));
                if !matches!(started, Some(Ok(()))) {
                    l.batching = false;
                }
            }
        }
        let chosen = l.chosen.as_deref() == Some(hit.id.as_str());
        Some((hit, pixels, chosen))
    })
    .flatten();
    let Some((hit, pixels, chosen)) = got else {
        cell.picture.set_pixels(None)?;
        return cell.waiting.set_shown(false);
    };
    let name = shape_name(&hit.id);
    cell.tile.set_name(&name);
    cell.tile
        .set_description(&format!("{} · {}", hit.set, licence_name(&hit)));
    cell.tile.set_chosen(chosen)?;
    if let Some(s) = shown() {
        s.tips.add(
            cell.tile.node(),
            &format!("{name} · {} · {}", hit.set, licence_name(&hit)),
        );
    }
    cell.waiting.set_shown(pixels.is_none())?;
    cell.picture.set_pixels(pixels)
}

/// A shape's name as read: its words ("discord-icon" → "discord icon").
fn shape_name(id: &str) -> String {
    id.split_once(':').map_or(id, |(_, n)| n).replace('-', " ")
}

/// A licence as people write it ("CC BY 4.0", "MIT").
fn licence_name(hit: &Hit) -> String {
    match &hit.credit {
        Some(c) => c.licence.clone(),
        None => match hit.licence.as_str() {
            "Apache-2.0" => "Apache 2.0".to_owned(),
            "CC0-1.0" => "CC0".to_owned(),
            other => other.to_owned(),
        },
    }
}

/// The shape of `hit` as shown: in the page's ink when it takes a colour,
/// in its own colours otherwise; none until it is drawn.
fn tinted(l: &mut Library, hit: &Hit) -> Option<Rc<Pixels>> {
    if let Some(p) = l.tinted.get(&hit.id) {
        return Some(Rc::clone(p));
    }
    let thumb = l.thumbs.get(&hit.id)?;
    let ink = (!hit.palette).then_some(l.ink);
    let mut bgra = Vec::with_capacity(thumb.as_raw().len());
    for p in thumb.pixels() {
        let a = u16::from(p[3]);
        let [r, g, b] = ink.unwrap_or([p[0], p[1], p[2]]);
        let times = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
        bgra.extend_from_slice(&[times(b), times(g), times(r), p[3]]);
    }
    let pixels = Rc::new(Pixels {
        width: thumb.width(),
        height: thumb.height(),
        bgra,
    });
    l.tinted.insert(hit.id.clone(), Rc::clone(&pixels));
    Some(pixels)
}

/// The shapes the cells asked for go to the loader together: those of one
/// collection in one request.
fn batch() {
    with(|l| {
        l.batching = false;
        let wanted = std::mem::take(&mut l.wanted);
        match &l.loader {
            Some(loader) if !wanted.is_empty() => loader.ask(wanted),
            _ => {
                for (id, _) in wanted {
                    l.svgs.remove(&id);
                }
            }
        }
    });
}

/// Shapes came from the loader: kept, and the cells filled again. One that
/// could not be had is no longer offered.
fn arrived() {
    let (lost, pending) = with(|l| {
        let Some(loader) = &l.loader else {
            return (false, None);
        };
        let mut lost = false;
        for ready in loader.take() {
            if let Some(thumb) = ready.thumb {
                l.thumbs.insert(ready.id.clone(), thumb);
            }
            lost |= ready.svg.is_none();
            l.svgs.insert(
                ready.id,
                match ready.svg {
                    Some(s) => Svg::Ready(s),
                    None => Svg::Failed,
                },
            );
        }
        if lost {
            let svgs = &l.svgs;
            l.hits
                .retain(|h| !matches!(svgs.get(&h.id), Some(Svg::Failed)));
            // Found, and none to be had: the library is out of reach.
            if l.hits.is_empty() && l.search == Search::Found {
                l.search = Search::Failed(Failed::Offline);
            }
        }
        let pending = l.pending.clone().and_then(|id| match l.svgs.get(&id) {
            Some(Svg::Ready(_)) | Some(Svg::Failed) => Some(id),
            _ => None,
        });
        (lost, pending)
    })
    .unwrap_or((false, None));
    if let Some(s) = shown() {
        if lost {
            show_state(&s);
        } else {
            let _ = s.grid.refill();
        }
    }
    if let Some(id) = pending {
        with(|l| l.pending = None);
        take(&id);
    }
}

/// The result `i` was chosen: the app wears it, at once when its shape is
/// here, else once it comes.
fn choose(i: usize) {
    let Some(id) = with(|l| l.hits.get(i).map(|h| h.id.clone())).flatten() else {
        return;
    };
    let ready = with(|l| matches!(l.svgs.get(&id), Some(Svg::Ready(_)))).unwrap_or(false);
    if ready {
        take(&id);
    } else {
        with(|l| l.pending = Some(id));
    }
}

/// The app wears the shape `id`, which is here.
fn take(id: &str) {
    let got = with(|l| {
        let hit = l.hits.iter().find(|h| h.id == id)?.clone();
        match l.svgs.get(id) {
            Some(Svg::Ready(svg)) => Some((hit, Arc::clone(svg))),
            _ => None,
        }
    })
    .flatten();
    if let Some((hit, svg)) = got {
        super::apps_editor::take_shape(&hit, &svg);
    }
}

/// Reads the names carried in the app, off this thread: once per editor.
fn read_names() {
    let go = with(|l| {
        let go = l.index.is_none() && !l.reading;
        l.reading |= go;
        go
    })
    .unwrap_or(false);
    if !go {
        return;
    }
    let poster = shown().and_then(|s| s.cx.ui.poster().ok());
    let started = poster.map(|poster| {
        std::thread::Builder::new()
            .name("vanta-icon-names".into())
            .spawn(move || {
                let index = icon_index::bundled();
                poster.post(move || got_names(index));
            })
    });
    if !matches!(started, Some(Ok(_))) {
        with(|l| l.reading = false);
    }
}

/// The names were read: searched again, with them.
fn got_names(index: Index) {
    let had = with(|l| {
        l.reading = false;
        l.index = Some(Arc::new(index));
        // Searched again here, the name from its widest step; the library
        // is not asked again for the same words (its answer, come already
        // or on its way, is still for them).
        l.asked = None;
        if l.auto {
            l.step = 0;
        }
    });
    if had.is_some() {
        search();
    }
}

/// Searches the words now: the names carried in the app answer at once,
/// the library once typing has rested.
fn search() {
    let words = with(|l| {
        let mut words = l.words();
        if Some(&words) == l.asked.as_ref() {
            return None;
        }
        l.local.clear();
        if let Some(index) = &l.index {
            if l.auto {
                // The widest step of the name that finds shapes here.
                let found =
                    (l.step..l.steps.len()).find(|i| !index.search(&l.steps[*i], 1).is_empty());
                if let Some(i) = found {
                    l.step = i;
                    words = l.words();
                }
            }
            l.local = index.search(&words, LOCAL);
        }
        l.asked = Some(words.clone());
        let answered = l.answer.as_ref().filter(|(w, _)| *w == words);
        l.hits = answered.map_or_else(
            || l.local.clone(),
            |(_, hits)| iconify::merged(&l.local, hits),
        );
        let waits = l.local.is_empty() && answered.is_none();
        if l.thumbs.len() > MOST_DRAWN {
            // Only the shapes shown stay drawn; the others are read again
            // from this PC if they come back.
            let shown: HashSet<&str> = l.hits.iter().map(|h| h.id.as_str()).collect();
            l.thumbs.retain(|id, _| shown.contains(id.as_str()));
            l.tinted.retain(|id, _| shown.contains(id.as_str()));
            l.svgs
                .retain(|id, s| matches!(s, Svg::Loading) || shown.contains(id.as_str()));
        }
        l.search = if words.is_empty() {
            Search::Idle
        } else if waits {
            Search::Waiting
        } else {
            Search::Found
        };
        Some(words)
    })
    .flatten();
    if let Some(s) = shown() {
        show_state(&s);
        if words.is_some() {
            s.grid.bring_into_view(0, false);
        }
    }
    ask_soon();
}

/// The library is asked for the words once typing rests (at once for the
/// app's name), unless it was asked for them already.
fn ask_soon() {
    let plan = with(|l| {
        let words = l.asked.clone()?;
        if words.is_empty() || l.remote_asked.as_ref() == Some(&words) {
            return None;
        }
        Some((l.typed, if l.auto { Duration::ZERO } else { REST }))
    })
    .flatten();
    let (Some((typed, wait)), Some(s)) = (plan, shown()) else {
        return;
    };
    let _ = s.cx.ui.after(wait, move || {
        if with(|l| l.typed == typed).unwrap_or(false) {
            ask();
        }
    });
}

/// Asks the library for the words searched, off this thread.
fn ask() {
    let words = with(|l| {
        let words = l.asked.clone()?;
        if words.is_empty() || l.remote_asked.as_ref() == Some(&words) {
            return None;
        }
        l.remote_asked = Some(words.clone());
        l.asking += 1;
        Some(words)
    })
    .flatten();
    let Some(words) = words else {
        return;
    };
    let poster = shown().and_then(|s| s.cx.ui.poster().ok());
    let started = poster.map(|poster| {
        let asked = words.clone();
        std::thread::Builder::new()
            .name("vanta-icon-search".into())
            .spawn(move || {
                let answer = iconify::search(&asked);
                poster.post(move || answered(&asked, answer));
            })
    });
    if !matches!(started, Some(Ok(_))) {
        with(|l| l.asking -= 1);
    }
}

/// The library answered for `words`: what only it found is added after
/// what is here. An answer for words since replaced is let go.
fn answered(words: &str, answer: std::result::Result<Vec<Hit>, Failed>) {
    let again = with(|l| {
        l.asking = l.asking.saturating_sub(1);
        if l.asked.as_deref() != Some(words) {
            return false;
        }
        match answer {
            // Nothing anywhere under these words: the app's name is tried
            // shorter.
            Ok(hits)
                if hits.is_empty()
                    && l.local.is_empty()
                    && l.auto
                    && l.step + 1 < l.steps.len() =>
            {
                l.step += 1;
                return true;
            }
            Ok(hits) => {
                l.hits = iconify::merged(&l.local, &hits);
                l.search = Search::Found;
                l.answer = Some((words.to_owned(), hits));
            }
            // What is here stays when the library can't be reached; it is
            // asked again with the next search.
            Err(why) => {
                l.remote_asked = None;
                if l.local.is_empty() {
                    l.search = Search::Failed(why);
                }
            }
        }
        false
    })
    .unwrap_or(false);
    if again {
        search();
    } else if let Some(s) = shown() {
        show_state(&s);
    }
}

/// The app's own name is searched again, as when the pane opened.
fn search_name() {
    let name = with(|l| {
        l.query = l.name.clone();
        l.auto = true;
        l.step = 0;
        l.typed += 1;
        l.name.clone()
    });
    if let (Some(name), Some(s)) = (name, shown()) {
        let _ = s.field.set_text(&name);
    }
    search();
}

/// The library is asked again, and the shapes it could not give.
fn again() {
    with(|l| {
        l.asked = None;
        l.remote_asked = None;
        l.answer = None;
        l.svgs.retain(|_, s| !matches!(s, Svg::Failed));
    });
    search();
}

/// The count, the grid and the message as the search stands.
fn show_state(s: &Shown) {
    let Some((count, text, message)) = with(|l| (l.hits.len(), l.count_text(), l.message())) else {
        return;
    };
    let _ = s.count.set_text(&text);
    if s.grid.count() == count {
        let _ = s.grid.refill();
    } else {
        s.grid.set_count(count);
    }
    let shows = message.and_then(|m| s.messages.iter().find(|(k, _)| *k == m).map(|(_, n)| *n));
    let all: HashSet<NodeId> = s.messages.iter().map(|(_, n)| *n).collect();
    let place = s.place;
    s.cx.change_tree(move |tree| {
        // The page may have been built again since: its nodes are others.
        if !tree.contains(place) {
            return;
        }
        for n in &all {
            if Some(*n) != shows && tree.contains(*n) {
                tree.detach(*n);
            }
        }
        if let Some(n) = shows.filter(|n| tree.contains(*n)) {
            if tree.parent(n).is_none() {
                tree.append(place, n);
            }
        }
    });
}
