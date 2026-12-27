//! The capture panel (`05` C8), Alt+X by default
//! ([`vanta_core::shortcut::Action::CapturePanel`]): a tall Frosted panel at
//! the main screen's far edge, over the game. Its three large buttons save
//! the replay, start and end a recording and take a screenshot; under them
//! how loud the PC and the microphone are, what is captured, how well, what
//! the drive has room for, and the last captures.
//!
//! Escape, the shortcut again, its close button or going elsewhere closes
//! it. It is left out of videos and screenshots
//! (`WDA_EXCLUDEFROMCAPTURE`), and while it is open the program under it
//! still counts as in front ([`crate::recorder_host::panel_over`]).
//!
//! `#![allow(unsafe_code)]`: its window's display affinity.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use vanta_capture::codec::Preset;
use vanta_capture::names::What;
use vanta_capture::shelf::Shot;
use vanta_core::settings::Settings;
use vanta_core::shortcut::Action;
use vanta_ui::glass::{self, Backdrop, Kind as GlassKind, Material};
use vanta_ui::icon::Icon;
use vanta_ui::input::{Event, Interactive, Key, Mods};
use vanta_ui::layout::{
    Align, Direction, Grid, GridCell, Insets, Kind, Leaf, NodeId, Props, Size, Stack, Track, Tree,
};
use vanta_ui::micro::Morph;
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::{radius, space, Theme, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::ui::Ui;
use vanta_ui::view::{Build, Builder, View};
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::chart::BarMeter;
use vanta_ui::widgets::frame::{Card, Tile};
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::status::KeyCap;
use vanta_ui::widgets::{Access, Context, Pin as Pinned, Widget};
use vanta_ui::window::Window;
use windows::core::Result;
use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE};

use super::capture_files::{self, There as Room};
use super::capture_page::{self, save, saved, PRESETS};
use super::capture_shelf::{self, day_of, length_words, time_words, Filter};
use super::capture_sources::{self, Line, There};
use super::capture_tile::{self, CaptureTile};
use super::health_clean::bytes as size_words;
use super::widgets_panel::{place, work_area, PAD};
use super::{capture_gallery, capture_host, capture_video, keys};
use crate::i18n::{tr, trf};
use crate::recorder::{Ask, State};
use crate::recorder_host;

/// Its width (`05` C8).
const WIDTH: f32 = 420.0;
/// The icon of a large button.
const MARK: f32 = 28.0;
/// The last captures shown, and how many beside each other.
const LAST: usize = 4;
const ACROSS: usize = 2;
/// How often the meters are read while it is open.
const METERS: Duration = Duration::from_millis(66);
/// How much of a meter's height is left when it is read again: it falls
/// slower than the sound does.
const FALLS: f32 = 0.82;
/// How long a check mark says that it was saved.
const SAID: Duration = Duration::from_millis(1600);
/// The window going inactive (winuser.h's `WM_ACTIVATE`).
const WM_ACTIVATE: u32 = 0x0006;

thread_local! {
    static OPEN: RefCell<Option<Rc<Open>>> = RefCell::default();
    /// The meters' ticks: a new count ends the one before.
    static TICKS: Cell<u64> = const { Cell::new(0) };
    /// Light or dark whatever Windows' own is (the design gate's
    /// pictures).
    static MODE: Cell<Option<Theme>> = const { Cell::new(None) };
    /// A part of the screen is being drawn for it: going there does not
    /// close it.
    static DRAWS: Cell<bool> = const { Cell::new(false) };
}

/// The panel while it is open.
struct Open {
    window: Window,
    view: View,
    _glass: glass::Plate,
    shown: Rc<RefCell<Option<Rc<Pieces>>>>,
    /// The last captures, once they are read.
    shots: Rc<RefCell<Vec<Shot>>>,
}

/// What changes while it is open.
struct Pieces {
    says: Value,
    actions: [Action3; 3],
    /// What stands under them.
    under: [Under; 3],
    meters: [BarMeter; 2],
    levels: Cell<[f32; 2]>,
    quiet: Quiet,
    presets: Select,
    room: Value,
    tiles: Vec<CaptureTile>,
    cx: Rc<Context>,
}

/// The line under the meters while nothing is recorded, and what it is in.
struct Quiet {
    holder: NodeId,
    line: Value,
    on: Cell<bool>,
}

/// What stands under a large button's name: that it is off, or its
/// shortcut's caps.
type Under = (Option<&'static str>, Vec<String>);

/// One of the three large buttons.
struct Action3 {
    what: What,
    tile: Tile,
    mark: Mark,
    label: Value,
    /// Another check mark's time begins.
    turn: Rc<Cell<u64>>,
}

fn current() -> Option<Rc<Open>> {
    OPEN.with(|o| o.borrow().clone())
}

fn pieces() -> Option<Rc<Pieces>> {
    current()?.shown.borrow().clone()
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

/// Its last captures' tiles (tests).
pub fn tiles() -> Vec<CaptureTile> {
    pieces().map_or_else(Vec::new, |p| p.tiles.clone())
}

/// Opens it light or dark whatever Windows' own mode is, until `None`
/// (the design gate's pictures).
#[doc(hidden)]
pub fn picture_in(mode: Option<Theme>) {
    MODE.set(mode);
}

/// Alt+X: opens it, or closes it when it is open.
pub fn toggle() -> Result<()> {
    if is_open() {
        close();
        return Ok(());
    }
    if super::parts::no_capture() {
        return Ok(());
    }
    open()
}

/// Closes it: nothing of it is left, and nothing listens for how loud it
/// is.
pub fn close() {
    let Some(open) = OPEN.with(|o| o.borrow_mut().take()) else {
        return;
    };
    TICKS.with(|t| t.set(t.get() + 1));
    DRAWS.set(false);
    recorder_host::ask(Ask::Meters(false));
    recorder_host::panel_over(false);
    open.window.close();
    super::capture_frames::forget_unshown();
    if let Some(app) = super::App::running() {
        app.gone();
    }
}

fn open() -> Result<()> {
    let Some(ui) = super::ui_now()? else {
        return Ok(());
    };
    let Some((work, scale)) = work_area() else {
        return Ok(());
    };
    let rect = place(work, WIDTH, scale, crate::i18n::is_arabic());
    let theme = MODE.get().unwrap_or_else(super::bar::system_theme);
    // Before it takes the front from the game.
    recorder_host::panel_over(true);
    let window = Window::island(&ui, rect, theme, scale)?;
    window.set_title(tr("Capture"))?;
    if let Some(hwnd) = window.hwnd() {
        // SAFETY: a window of this thread.
        unsafe {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
    }
    window.use_host_backdrop();
    let (w, h) = window.size();
    let glass = glass::Plate::new(
        &ui,
        Material::new(GlassKind::Frosted),
        Backdrop::Host,
        radius::LG,
        theme,
        scale,
    )?;
    glass.set_size(&ui, w, h)?;
    window.root().Children()?.InsertAtBottom(glass.visual())?;
    let shown: Rc<RefCell<Option<Rc<Pieces>>>> = Rc::default();
    let shots: Rc<RefCell<Vec<Shot>>> = Rc::default();
    let build: Build = {
        let (shown, shots) = (Rc::clone(&shown), Rc::clone(&shots));
        Rc::new(move |b| {
            let pieces = Rc::new(build(b, &shots.borrow())?);
            b.keep(Rc::clone(&pieces) as Rc<dyn std::any::Any>);
            *shown.borrow_mut() = Some(pieces);
            Ok(())
        })
    };
    let view = View::over(
        &ui,
        &window,
        theme,
        super::direction(),
        super::menu::words(),
        build,
        None,
    )?;
    view.on_input(|_, event| {
        if let Event::Key(_, chord) = event {
            if chord.mods == Mods::NONE && chord.key == Key::ESCAPE {
                close();
            }
        }
        Ok(())
    });
    window.on_message(WM_ACTIVATE, |w, _| {
        // The low word: WA_INACTIVE (0) when another window takes over.
        if w & 0xFFFF == 0 && !DRAWS.get() {
            // Closed after the message: its window goes in its turn.
            if let Some(ui) = Ui::current() {
                let _ = ui.after(Duration::ZERO, close);
            }
        }
    });
    let open = Rc::new(Open {
        window: window.clone(),
        view,
        _glass: glass,
        shown,
        shots,
    });
    OPEN.with(|o| *o.borrow_mut() = Some(open));
    capture_files::ask_again();
    follow(&saved());
    capture_video::read(&ui, || settings_changed(&saved()));
    listed_again();
    window.show(true);
    window.take_foreground();
    if let Some(p) = pieces() {
        window.focus(Some(p.actions[0].tile.node()), Some(false));
    }
    recorder_host::ask(Ask::Meters(true));
    tick();
    Ok(())
}

// ------------------------------------------------------- what it follows

/// The recorder's state is another.
pub fn recorder_changed() {
    if is_open() {
        // One that was started now is told to listen as well.
        recorder_host::ask(Ask::Meters(true));
        follow(&saved());
    }
}

/// Another setting was chosen, here or on the page.
pub fn settings_changed(s: &Settings) {
    if is_open() {
        follow(s);
    }
}

/// What was saved is another: the last captures are read again.
pub fn listed_again() {
    let Some(open) = current() else {
        return;
    };
    capture_shelf::read(open.view.ui(), |shots| {
        let Some(open) = current() else {
            return;
        };
        let (groups, _) = capture_shelf::groups(&shots, Filter::default(), LAST);
        let mut last: Vec<Shot> = groups.into_iter().flat_map(|g| g.shots).collect();
        last.sort_by_key(|s| std::cmp::Reverse(s.made));
        let was = open.shots.replace(last.clone());
        if was == last {
            return;
        }
        // Built again with them, the focus where it was.
        let words = super::menu::words();
        let (theme, direction) = (open.view.theme(), open.view.direction());
        if let Err(e) = open.view.restyle(theme, direction, words) {
            crate::log::error("capture panel", &e);
        }
        follow(&saved());
        let news = last.first().filter(|s| !was.contains(s));
        if let (Some(shot), false) = (news, was.is_empty()) {
            say_saved(shot.what);
        }
    });
}

/// A check mark on the button of what was saved, for a moment.
fn say_saved(what: What) {
    let Some(p) = pieces() else {
        return;
    };
    let Some(a) = p.actions.iter().find(|a| a.what == what) else {
        return;
    };
    // The recording's own icon says that it ended.
    if what == What::Recording {
        return;
    }
    let turn = a.turn.get() + 1;
    a.turn.set(turn);
    let (turns, mark, resting) = (Rc::clone(&a.turn), a.mark.clone(), icon_at_rest(what));
    let shown = a.mark.set(Icon::Check).and_then(|()| {
        p.cx.ui.after(SAID, move || {
            if turns.get() == turn {
                let _ = mark.set(resting);
            }
        })
    });
    if let Err(e) = shown {
        crate::log::error("capture panel", &e);
    }
}

fn icon_at_rest(what: What) -> Icon {
    match what {
        What::Clip => Icon::RotateCcwClock,
        What::Recording => Icon::Video,
        What::Screenshot => Icon::Camera,
    }
}

fn follow(s: &Settings) {
    // Other words or caps under the buttons are other widgets.
    if let (Some(p), Some(open)) = (pieces(), current()) {
        if p.under != under(s) {
            made_again(&open);
        }
    }
    if let Some(Err(e)) = pieces().map(|p| p.show(s)) {
        crate::log::error("capture panel", &e);
    }
}

/// Reads the meters, and how long the recording is, while it is open.
fn tick() {
    let count = TICKS.with(|t| {
        t.set(t.get() + 1);
        t.get()
    });
    next(count);
}

fn next(count: u64) {
    let (Some(p), Some(ui)) = (pieces(), Ui::current()) else {
        return;
    };
    if let Err(e) = p.hear() {
        crate::log::error("capture panel", &e);
    }
    let _ = ui.after(METERS, move || {
        if TICKS.with(Cell::get) == count && is_open() {
            next(count);
        }
    });
}

/// How it stands, in words.
fn state_words() -> String {
    let status = recorder_host::status();
    let doing = capture_host::doing();
    match status.recorded() {
        Some(long) => [doing, length_words(long.as_secs())].join(" · "),
        None => doing,
    }
}

impl Pieces {
    fn show(&self, s: &Settings) -> Result<()> {
        self.says.set_text(&state_words())?;
        let status = recorder_host::status();
        let records = matches!(status.state, State::Recording | State::Held);
        let counts = status.counts.is_some();
        for a in &self.actions {
            if a.what != What::Recording {
                continue;
            }
            let on = records || counts;
            a.mark.set(if on { Icon::Square } else { Icon::Video })?;
            let words = if on { tr("Stop") } else { tr("Record") };
            a.label.set_text(words)?;
            a.tile.set_name(words);
            a.tile.set_chosen(on)?;
        }
        let preset = capture_video::preset(s);
        let i = PRESETS.iter().position(|(p, ..)| *p == preset);
        self.presets.set_chosen(i)?;
        self.say_quiet();
        self.room.set_text(&self.room_words(s))
    }

    /// Why the meters stand still, while they do.
    fn say_quiet(&self) {
        let on = is_quiet();
        if self.quiet.on.replace(on) == on {
            return;
        }
        let (holder, line) = (self.quiet.holder, self.quiet.line.node());
        self.cx.change_tree(move |tree| {
            if on {
                tree.append(holder, line);
            } else {
                tree.detach(line);
            }
        });
    }

    /// "212 GB free, about 24 hours of video".
    fn room_words(&self, s: &Settings) -> String {
        let folder = capture_files::folder(s);
        let room = folder.and_then(|f| capture_files::drive_of(&self.cx, &f));
        let free = match room {
            None => return "…".to_owned(),
            Some(Room::Gone) => return tr("The drive isn't connected.").to_owned(),
            Some(Room::Free(free)) => free,
        };
        let size = size_words(free);
        let Some(pc) = capture_video::pc() else {
            return trf("{} free", &[&size]);
        };
        let video = capture_video::wanted(s, &pc.has).made_by(&pc.has, pc.bright);
        let minute = u64::from(capture_page::minute(&pc, &video, s)).max(1) * 1_000_000;
        match hours(free, minute) {
            0 => trf("{} free", &[&size]),
            n => crate::i18n::trn("{} free, room for about {} hours of video", n, &[&size, &n]),
        }
    }

    /// The meters, and the recording's time.
    fn hear(&self) -> Result<()> {
        let was = self.levels.get();
        let now = recorder_host::levels().unwrap_or_default();
        let levels = [0, 1].map(|i| now[i].max(was[i] * FALLS));
        self.levels.set(levels);
        for (meter, level) in self.meters.iter().zip(levels) {
            // Not moved for what nobody sees.
            if (meter.value() - f64::from(level)).abs() > 0.004 {
                meter.set_value(f64::from(level.clamp(0.0, 1.0)))?;
            }
        }
        if recorder_host::status().since.is_some() {
            self.says.set_text(&state_words())?;
        }
        Ok(())
    }
}

/// Nothing is recorded, so nothing is heard.
fn is_quiet() -> bool {
    let state = recorder_host::status().state;
    matches!(state, State::Off | State::Waiting | State::Failed)
}

/// So many hours of video fit in `free` bytes, at so many a minute; what
/// is always left free is not counted.
fn hours(free: u64, minute: u64) -> u64 {
    let room = free.saturating_sub(vanta_capture::film::LEAST_FREE);
    room / (minute * 60).max(1)
}

// ------------------------------------------------------------ the pieces

/// An icon that turns into another.
#[derive(Clone)]
struct Mark(Rc<MarkInner>);

struct MarkInner {
    node: NodeId,
    morph: Morph,
}

impl Mark {
    fn new(cx: &Rc<Context>, tree: &mut Tree, pair: (Icon, Icon)) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(MARK, MARK))),
            Props::default(),
        );
        let colour = cx.colour(TEXT_PRIMARY);
        let morph = Morph::new(&cx.ui, pair, pair.0, MARK, colour, cx.direction)?;
        Ok(Self(Rc::new(MarkInner { node, morph })))
    }

    fn set(&self, icon: Icon) -> Result<()> {
        self.0.morph.set(icon)
    }
}

impl Widget for Mark {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        scene.show(tree, self.0.node, self.0.morph.visual())
    }

    fn place(&self, _tree: &Tree) -> Result<()> {
        Ok(())
    }

    fn interactive(&self, _map: &mut HashMap<NodeId, Interactive>) {}

    fn input(&self, _window: &Window, _event: &Event) -> Result<bool> {
        Ok(false)
    }

    fn access(&self, _out: &mut Vec<Access>) {}

    fn pin(&self, _pin: Option<Pinned>) -> Result<()> {
        Ok(())
    }
}

fn column(b: &mut Builder, gap: f32) -> NodeId {
    b.tree().add(
        Kind::Stack(Stack::column().gap(gap).align(Align::Stretch)),
        Props::aligned(Align::Stretch, Align::Start),
    )
}

fn row(b: &mut Builder, gap: f32) -> NodeId {
    b.tree().add(
        Kind::Stack(Stack::row().gap(gap).align(Align::Center)),
        Props::aligned(Align::Stretch, Align::Start),
    )
}

fn flex(b: &mut Builder, node: NodeId) {
    let props = b.tree().props(node);
    b.tree().set_props(node, Props { flex: 1.0, ..props });
}

fn build(b: &mut Builder, shots: &[Shot]) -> Result<Pieces> {
    let cx = Rc::clone(b.cx());
    let s = saved();
    let fill = || Props::aligned(Align::Stretch, Align::Stretch);
    // What scrolls runs on to the panel's end.
    let inside = Insets {
        bottom: 0.0,
        ..Insets::all(PAD)
    };
    let pad = b.tree().add(Kind::Padding(inside), fill());
    let page = b.page();
    b.tree().append(page, pad);
    let all = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4]).align(Align::Stretch)),
        fill(),
    );
    b.tree().append(pad, all);

    // Its name and how it stands; the settings and the way out.
    let head = row(b, space::SCALE[1]);
    b.tree().append(all, head);
    let words = b.tree().add(Kind::Stack(Stack::column()), Props::default());
    flex(b, words);
    b.tree().append(head, words);
    let title = Label::new(&cx, b.tree(), tr("Capture"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(words, title.node());
    b.still(title);
    let says = Value::new(&cx, b.tree(), state_words(), Style::CAPTION, TEXT_SECONDARY).status();
    b.tree().append(words, says.node());
    b.still(says.clone());
    let buttons: [(Icon, &str, fn()); 2] = [
        (Icon::Settings, tr("All capture settings"), settings),
        (Icon::X, tr("Close"), close),
    ];
    for (icon, name, does) in buttons {
        let button = IconButton::new(&cx, b.tree(), icon, name, Variant::Ghost)?;
        b.tip(button.node(), name);
        b.tree().append(head, button.node());
        button.on_invoke(does);
        b.live(button);
    }

    let foot = Insets {
        bottom: PAD,
        ..Insets::all(0.0)
    };
    let rolls = b.tree().add(
        Kind::Padding(foot),
        Props::aligned(Align::Stretch, Align::Start),
    );
    let content = column(b, space::SCALE[4]);
    b.tree().append(rolls, content);
    let actions = actions(b, content, &s)?;
    let (meters, quiet) = meters(b, content)?;
    let (presets, room) = choices(b, content, &s)?;
    let tiles = last(b, content, shots, &s)?;
    let scroll = ScrollView::new(&cx, b.tree(), rolls, tr("Capture"))?;
    let node = scroll.node();
    b.tree().set_props(
        node,
        Props {
            flex: 1.0,
            ..fill()
        },
    );
    b.tree().append(all, node);
    b.live(scroll);
    Ok(Pieces {
        says,
        actions,
        under: under(&s),
        meters,
        levels: Cell::default(),
        quiet,
        presets,
        room,
        tiles,
        cx,
    })
}

/// The Capture page, and the panel goes.
fn settings() {
    close();
    let shown = super::App::running().map(|a| a.show_option("Instant replay", "Capture"));
    if let Some(Err(e)) = shown {
        crate::log::error("capture panel", &e);
    }
}

/// The three large buttons.
fn actions(b: &mut Builder, to: NodeId, s: &Settings) -> Result<[Action3; 3]> {
    let grid = b.tree().add(
        Kind::Grid(Grid::new(vec![Track::Flex(1.0); 3]).gaps(space::SCALE[2], 0.0)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(to, grid);
    let [replay, video, picture] = under(s);
    let save = (tr("Save replay"), replay);
    let record = (tr("Record"), video);
    let shoot = (tr("Screenshot"), picture);
    Ok([
        action(b, (grid, 0), What::Clip, save)?,
        action(b, (grid, 1), What::Recording, record)?,
        action(b, (grid, 2), What::Screenshot, shoot)?,
    ])
}

/// What stands under the three with `s`.
fn under(s: &Settings) -> [Under; 3] {
    // It says so itself: there is nothing to save.
    let off = (!s.capture_replay).then(|| tr("Off"));
    [
        (off, keys_of(s, Action::SaveReplay)),
        (None, keys_of(s, Action::RecordVideo)),
        (None, keys_of(s, Action::Screenshot)),
    ]
}

/// The caps of `action`'s shortcut; none when it has none.
fn keys_of(s: &Settings, action: Action) -> Vec<String> {
    s.shortcuts.get(action).map_or_else(Vec::new, keys::caps)
}

fn action(
    b: &mut Builder,
    (grid, at): (NodeId, usize),
    what: What,
    (name, (off, keys)): (&str, Under),
) -> Result<Action3> {
    let cx = Rc::clone(b.cx());
    let tile = Tile::new(&cx, b.tree(), name, space::SCALE[2])?.inset(b.tree(), space::SCALE[3]);
    let node = tile.node();
    b.tree().set_props(
        node,
        Props {
            cell: GridCell::at(0, at),
            ..Props::aligned(Align::Stretch, Align::Stretch)
        },
    );
    b.tree().append(grid, node);
    let into = tile.content();
    b.tree().set_kind(
        into,
        Kind::Stack(Stack::column().gap(space::SCALE[2]).align(Align::Center)),
    );
    let other = match what {
        What::Recording => Icon::Square,
        _ => Icon::Check,
    };
    let mark = Mark::new(&cx, b.tree(), (icon_at_rest(what), other))?;
    b.tree().append(into, mark.node());
    // As wide as its words, in the middle; both are named by the tile.
    let label = Value::new(&cx, b.tree(), name, Style::BODY_STRONG, TEXT_PRIMARY)
        .centred()
        .unread();
    b.tree().append(into, label.node());
    let line = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[1]).align(Align::Center)),
        Props {
            min: Size::new(0.0, vanta_ui::tokens::widget::KEY_CAP),
            ..Props::default()
        },
    );
    b.tree().append(into, line);
    b.live(tile.clone());
    b.still(mark.clone());
    b.still(label.clone());
    let said = off.map_or_else(|| keys.join("+"), str::to_owned);
    tile.set_description(&said);
    if let Some(off) = off {
        let off = Label::new(&cx, b.tree(), off, Style::CAPTION, TEXT_SECONDARY).unread();
        b.tree().append(line, off.node());
        b.still(off);
    } else {
        // Left to right in any language, as the settings show them.
        let mut keys = keys;
        if cx.direction == Direction::Rtl {
            keys.reverse();
        }
        for key in keys {
            let cap = KeyCap::new(&cx, b.tree(), &key)?;
            b.tree().append(line, cap.node());
            b.still(cap);
        }
    }
    tile.on_invoke(move || {
        recorder_host::ask(match what {
            What::Clip => Ask::Save(None),
            What::Recording => Ask::Record,
            What::Screenshot => Ask::Screenshot,
        });
    });
    Ok(Action3 {
        what,
        tile,
        mark,
        label,
        turn: Rc::default(),
    })
}

/// Two beside each other, as wide as one another.
fn halves(b: &mut Builder, to: NodeId, gap: f32) -> NodeId {
    let grid = b.tree().add(
        Kind::Grid(Grid::new(vec![Track::Flex(1.0); 2]).gaps(gap, 0.0)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(to, grid);
    grid
}

/// Half `at` of `grid`: a column.
fn half(b: &mut Builder, grid: NodeId, at: usize) -> NodeId {
    let half = column(b, space::SCALE[1]);
    let props = b.tree().props(half);
    let cell = GridCell::at(0, at);
    b.tree().set_props(half, Props { cell, ..props });
    b.tree().append(grid, half);
    half
}

/// How loud the PC and the microphone are.
fn meters(b: &mut Builder, to: NodeId) -> Result<([BarMeter; 2], Quiet)> {
    let cx = Rc::clone(b.cx());
    let card = Card::new(&cx, b.tree(), space::SCALE[3])?;
    b.tree().append(to, card.node());
    let into = card.content();
    b.still(card);
    let both = halves(b, into, space::SCALE[6]);
    let meter = |b: &mut Builder, at, icon, name: &str| -> Result<BarMeter> {
        let line = half(b, both, at);
        let label = Label::new(&cx, b.tree(), name, Style::CAPTION, TEXT_SECONDARY)
            .unread()
            .icon(b.tree(), icon);
        b.tree().append(line, label.node());
        b.still(label);
        let meter = BarMeter::new(&cx, b.tree(), name, 0.0)?;
        b.tree().append(line, meter.node());
        b.still(meter.clone());
        Ok(meter)
    };
    let pc = meter(b, 0, Icon::Volume2, tr("The PC's sound"))?;
    let mic = meter(b, 1, Icon::Mic, tr("Microphone"))?;
    let says = tr("They move while something is recorded.");
    let line = Value::new(&cx, b.tree(), says, Style::CAPTION, TEXT_SECONDARY);
    b.still(line.clone());
    let on = is_quiet();
    if on {
        b.tree().append(into, line.node());
    }
    let quiet = Quiet {
        holder: into,
        line,
        on: Cell::new(on),
    };
    Ok(([pc, mic], quiet))
}

/// What is captured and how well, beside each other, and under them what
/// the drive has room for.
fn choices(b: &mut Builder, to: NodeId, s: &Settings) -> Result<(Select, Value)> {
    let cx = Rc::clone(b.cx());
    let line = column(b, space::SCALE[2]);
    b.tree().append(to, line);
    let both = halves(b, line, space::SCALE[2]);
    let named = |b: &mut Builder, at, title: &str| {
        let half = half(b, both, at);
        let label = Label::new(&cx, b.tree(), title, Style::CAPTION, TEXT_SECONDARY).unread();
        b.tree().append(half, label.node());
        b.still(label);
        half
    };
    let title = tr("What is captured");
    let of = named(b, 0, title);
    source(b, of, title)?;
    let title = tr("Video quality");
    let of = named(b, 1, title);
    let presets = quality(b, of, title, s)?;
    let room = Value::new(&cx, b.tree(), "", Style::CAPTION, TEXT_SECONDARY);
    b.tree().append(line, room.node());
    b.still(room.clone());
    Ok((presets, room))
}

fn source(b: &mut Builder, to: NodeId, title: &str) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let there: There = capture_sources::there();
    let pin = capture_sources::pin();
    let lines: Vec<Line> = capture_sources::lines(&there, &pin);
    let labels = capture_sources::labels(&lines);
    let chosen = Some(capture_sources::chosen(&lines, &pin));
    let select = Select::new(&cx, &layer, b.tree(), title, &labels, chosen)?;
    b.tree().append(to, select.node());
    select.on_change(move |i| {
        // Drawn on the screen itself, which takes the front.
        DRAWS.set(true);
        capture_sources::choose(&lines, i, "", || {
            DRAWS.set(false);
            if let Some(open) = current() {
                open.window.take_foreground();
                rebuild(&open);
            }
        });
    });
    b.live(select);
    Ok(())
}

/// Built again: another part of the screen has a line of its own.
fn rebuild(open: &Rc<Open>) {
    made_again(open);
    follow(&saved());
}

/// Its widgets made anew, the focus where it was.
fn made_again(open: &Rc<Open>) {
    let words = super::menu::words();
    let (theme, direction) = (open.view.theme(), open.view.direction());
    if let Err(e) = open.view.restyle(theme, direction, words) {
        crate::log::error("capture panel", &e);
    }
}

fn quality(b: &mut Builder, to: NodeId, title: &str, s: &Settings) -> Result<Select> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let names = PRESETS.map(|(_, name, _)| tr(name).to_owned());
    let now = capture_video::preset(s);
    let i = PRESETS.iter().position(|(p, ..)| *p == now);
    let presets = Select::new(&cx, &layer, b.tree(), title, &names, i)?;
    b.tree().append(to, presets.node());
    presets.on_change(|i| {
        let preset: Preset = PRESETS[i].0;
        save(move |s| s.capture_preset = preset.word().into());
    });
    b.live(presets.clone());
    Ok(presets)
}

/// The last captures, and the way to all of them.
fn last(b: &mut Builder, to: NodeId, shots: &[Shot], s: &Settings) -> Result<Vec<CaptureTile>> {
    let cx = Rc::clone(b.cx());
    let line = column(b, space::SCALE[2]);
    b.tree().append(to, line);
    let head = row(b, space::SCALE[2]);
    b.tree().append(line, head);
    let title = Label::new(
        &cx,
        b.tree(),
        tr("Recent"),
        Style::BODY_STRONG,
        TEXT_PRIMARY,
    );
    let node = title.node();
    flex(b, node);
    b.tree().append(head, node);
    b.still(title.heading());
    let all = Button::new(&cx, b.tree(), tr("Open the gallery"), Variant::Secondary)?;
    if let Some(key) = s.shortcuts.get(Action::Gallery) {
        all.set_description(&key.to_string());
    }
    b.tree().append(head, all.node());
    all.on_invoke(|| {
        close();
        if let Err(e) = capture_gallery::open(None) {
            crate::log::error("capture panel", &e);
        }
    });
    b.live(all);
    if shots.is_empty() {
        let none = tr("What you capture shows here.");
        let none = Label::new(&cx, b.tree(), none, Style::CAPTION, TEXT_SECONDARY);
        b.tree().append(line, none.node());
        b.still(none);
        return Ok(Vec::new());
    }
    let gap = space::SCALE[2];
    let grid = b.tree().add(
        Kind::Grid(Grid::new(vec![Track::Flex(1.0); ACROSS]).gaps(gap, gap)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(line, grid);
    let mut tiles = Vec::new();
    for (i, shot) in shots.iter().enumerate() {
        let game = capture_shelf::game(&shot.path);
        let when = [day_of(shot), time_words(shot.made)].join(" · ");
        let tile = capture_tile::build(b, shot, (&game, &when), false)?;
        let node = tile.tile.node();
        b.tree().set_props(
            node,
            Props {
                cell: GridCell::at(i / ACROSS, i % ACROSS),
                ..Props::aligned(Align::Stretch, Align::Start)
            },
        );
        b.tree().append(grid, node);
        let of = shot.path.clone();
        tile.tile.on_invoke(move || {
            close();
            if let Err(e) = capture_gallery::open(Some((&of, false))) {
                crate::log::error("capture panel", &e);
            }
        });
        tiles.push(tile);
    }
    Ok(tiles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hours_that_fit_leave_out_what_stays_free() {
        let least = vanta_capture::film::LEAST_FREE;
        let minute = 150_000_000;
        assert_eq!(hours(least, minute), 0);
        assert_eq!(hours(least + 60 * minute - 1, minute), 0);
        assert_eq!(hours(least + 600 * minute, minute), 10);
    }
}
