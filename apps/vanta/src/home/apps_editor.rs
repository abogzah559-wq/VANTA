//! The editor of one app's icon (`07` P1.3): a sheet along the window's
//! end edge, over the Apps page, opened from an app's row (0.1.0's
//! editor).
//!
//! At its top the app's name and a close button, then the preview: the
//! icon as it will show, on three desktops (dark, light, the wallpaper's
//! middle) and on the taskbar between two other apps
//! ([`crate::icon_art::edit::preview`]). Under it four tabs, each a way
//! to dress the app:
//! - Original: the look every app wears, or its own icon whatever that
//!   is;
//! - Style: its own icon's symbol on a plate of its own;
//! - Library: a shape of the icon library on a plate of its own (`07`
//!   P1.5, [`super::apps_library`]): its shapes, then its style;
//! - Your image: a picture from this PC, its background taken away from
//!   its corners or by hand, on a plate of its own.
//!
//! A picture comes from Windows' file dialog, dropped on the window, or
//! pasted (`07` P1.4, [`crate::app_picture`]): read on a thread, then kept.
//!
//! Style, Library and Your image share the controls of the plate, the
//! symbol and the colours; a control that does nothing for the choice is disabled. The
//! tab chosen is what the app wears. A choice is kept as it is made
//! ([`crate::app_choice`]); the app takes it when the sheet closes, on a
//! thread, and the list shows it after.
//!
//! `#![allow(unsafe_code)]`: the files dropped on the window.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use vanta_ui::icon::Icon;
use vanta_ui::input::{Chord, Cursor, Event, Interactive, Key, Mods};
use vanta_ui::layout::{Align, Kind, NodeId, Props, Rect, Stack, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style as Type;
use vanta_ui::tokens::{radius, space, Color, ACCENT_PRESETS, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::choice::{RadioGroup, Toggle};
use vanta_ui::widgets::colour::{ColorPicker, ColorSwatchRow, PickerWords};
use vanta_ui::widgets::dialog::Sheet;
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::{Segmented, Tabs};
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Access, Range, Role, Widget};
use vanta_ui::window::Window;
use windows::core::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, HDROP};

use crate::app_choice::{self, Choice, Choices, Cut, Source, Styled};
use crate::app_list::{App, Folders};
use crate::app_picture::{self, Given};
use crate::file_dialog::{self, Owner};
use crate::i18n::{tr, trf};
use crate::icon_art::edit::{self, Dab, Stage};
use crate::icon_art::{looks, Border, Canvas, Fill, Glass, GlyphColour, Plate, Style};

/// The preview's icons: on a desktop (Windows' large icons are 48; the
/// preview's is larger, to be seen), on the taskbar (Windows'), DIP.
const DESK_ICON: f32 = 64.0;
const BAR_ICON: f32 = 24.0;
/// Windows 11's taskbar: its height and a button's width, DIP.
const TASKBAR: f32 = 48.0;
const BAR_BUTTON: f32 = 44.0;
/// A slider in the sheet: two thirds of one on a page, so that its row's
/// title fits beside it.
const SLIDER: f32 = vanta_ui::tokens::widget::SLIDER_WIDTH * 2.0 / 3.0;
/// The picture erased by hand, its side in DIP.
const ERASER: f32 = 160.0;
/// The app's own icon and a picture as read for the editor, pixels: a
/// picture is kept no larger than the master.
pub(super) const READ: u32 = 256;
/// The two sample apps beside it on the taskbar ([`looks::SAMPLES`]: the
/// browser and the files).
const BESIDE: [usize; 2] = [0, 6];
/// Quick colours after the accents: white, sRGB (one line of swatches
/// fills the sheet; black is the picker's lowest row).
const QUICK: [([u8; 3], &str); 1] = [([0xFF, 0xFF, 0xFF], "White")];
/// A gradient runs from its colour to the same this much darker (Oklab).
const GRADIENT: f32 = 0.12;
/// Two shades: the symbol's dark parts at this share of its colour.
const SHADE: f32 = 0.45;

/// The tabs, in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Original,
    Style,
    Library,
    Picture,
}

const TABS: [(Tab, &str); 4] = [
    (Tab::Original, "Original"),
    (Tab::Style, "Style"),
    (Tab::Library, "Library"),
    (Tab::Picture, "Your image"),
];

/// Library's two halves: its shapes, the chosen one's plate and colours
/// (0.1.0's; not "Style", the tab beside it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    Shapes,
    Style,
}

const PANES: [(Pane, &str); 2] = [(Pane::Shapes, "Shapes"), (Pane::Style, "Plate and colours")];

/// Where a picture was looked for in vain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unread {
    File,
    Clipboard,
}

/// Whose colour the picker sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Part {
    #[default]
    Plate,
    Symbol,
    Border,
}

const PARTS: [(Part, &str); 3] = [
    (Part::Plate, "Plate"),
    (Part::Symbol, "Symbol"),
    (Part::Border, "Border"),
];

/// The plate's shapes, as the shape list names them.
const SHAPES: [&str; 6] = [
    "No plate",
    "Squircle",
    "Rounded square",
    "Circle",
    "Hexagon",
    "Own corners",
];

/// The fills, as the fill list names them.
const FILLS: [&str; 9] = [
    "None",
    "Colour",
    "Gradient",
    "Clear glass",
    "Frosted glass",
    "Liquid glass",
    "Satin glass",
    "Smoked glass",
    "From the icon",
];

/// The symbol's colours, as the list names them.
const GLYPH_COLOURS: [&str; 3] = ["Its own", "One colour", "Two shades"];

/// The editing, while the sheet is open.
struct Editing {
    app: App,
    tab: Tab,
    /// What it wore when the sheet opened.
    before: Option<Choice>,
    /// Original's choice: its own icon, else the look for every app.
    own: bool,
    /// The style on its own icon, and the one on a picture (each kept
    /// while the other tab is chosen).
    style: Styled,
    picture: Styled,
    /// Whether a picture was chosen (Your image's style is worn only then).
    has_picture: bool,
    /// The style on a shape of the library, whether one was chosen (its
    /// style is worn only then), and the shape drawn; which half shows.
    library: Styled,
    has_shape: bool,
    shape: Option<Rc<Canvas>>,
    pane: Pane,
    /// What was given last had no picture VANTA reads.
    unread: Option<Unread>,
    /// The app's own icon, once read; the picture and its small copy.
    icon: Option<Rc<Canvas>>,
    image: Option<Rc<Canvas>>,
    small: Option<Rc<Canvas>>,
    part: Part,
    /// The sheet was opened: built again, it stands there at once.
    opened: bool,
    /// Another tab was chosen: its controls show from their top.
    to_top: bool,
    /// The brush's radius, a part of the picture's side.
    brush: f32,
    /// The colour every app's look would give it (none: its own), for
    /// Original's preview.
    every: Option<Rc<Canvas>>,
}

impl Editing {
    /// What it wears now.
    fn choice(&self) -> Option<Choice> {
        match self.tab {
            Tab::Original if self.own => Some(Choice::Own),
            Tab::Original => None,
            Tab::Style => Some(Choice::Styled(self.style.clone())),
            Tab::Library if self.has_shape => Some(Choice::Styled(self.library.clone())),
            Tab::Picture if self.has_picture => Some(Choice::Styled(self.picture.clone())),
            // No shape or picture yet: it wears what it did.
            Tab::Library | Tab::Picture => self.before.clone(),
        }
    }

    /// The style the controls show.
    fn styled(&self) -> &Styled {
        match self.tab {
            Tab::Library => &self.library,
            Tab::Picture => &self.picture,
            _ => &self.style,
        }
    }

    fn styled_mut(&mut self) -> &mut Styled {
        match self.tab {
            Tab::Library => &mut self.library,
            Tab::Picture => &mut self.picture,
            _ => &mut self.style,
        }
    }
}

/// The controls of a style, as shown.
struct Controls {
    shape: Select,
    corners: Slider,
    fill: Select,
    border: Toggle,
    border_width: Slider,
    shadow: Slider,
    size: Slider,
    size_row: SettingRow,
    across: Slider,
    down: Slider,
    turn: Slider,
    colour: Select,
    matched: Toggle,
    part: Segmented,
    swatches: ColorSwatchRow,
    picker: ColorPicker,
}

/// The sheet as shown.
struct Shown {
    sheet: Sheet,
    preview: Picture,
    close: NodeId,
    tabs: Tabs,
    scroll: ScrollView,
    controls: Option<Controls>,
    eraser: Option<Eraser>,
    scale: f32,
    rtl: bool,
}

thread_local! {
    static STATE: RefCell<Option<Editing>> = const { RefCell::new(None) };
    static SHOWN: RefCell<Weak<Shown>> = RefCell::default();
    /// The wallpaper read for the preview.
    static WALLS: RefCell<Walls> = RefCell::default();
    /// Closed before the shape chosen last in them had come, by their
    /// app's id: they wait for it.
    static LEFT: RefCell<HashMap<String, Editing>> = RefCell::default();
    /// A picture to show in place of the wallpaper (tests and the gate's
    /// pictures).
    static WALL: RefCell<Option<Rc<Canvas>>> = const { RefCell::new(None) };
    /// A picture to take in place of asking for one (tests).
    static GIVEN: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// What the clipboard is taken to hold (tests).
    static HELD: RefCell<Option<Option<Given>>> = const { RefCell::new(None) };
    /// An app is taking its choice.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// What is put on next, in order: only one at a time changes the
    /// shortcuts.
    static WAITS: RefCell<VecDeque<Batch>> = RefCell::default();
    /// The apps whose choice could not be put on, by id: chosen again, it
    /// is tried again.
    static MISSED: RefCell<HashSet<String>> = RefCell::default();
    /// How many pictures are read.
    static READING: Cell<u32> = const { Cell::new(0) };
    /// The settings window, while the sheet shows on it: files may be
    /// dropped on it, and Paste reads the clipboard for it.
    static HOST: Cell<Option<HWND>> = const { Cell::new(None) };
}

/// The wallpaper, read once at each size it is shown at.
#[derive(Default)]
struct Walls {
    /// Which one: its file, and when that was written.
    of: Option<(PathBuf, std::time::SystemTime)>,
    /// None: it is being read, or cannot be.
    by_size: HashMap<(u32, u32), Option<Rc<Canvas>>>,
}

/// An app is taking its choice, or a picture is read (tests).
#[must_use]
pub fn busy() -> bool {
    putting_on() || READING.with(Cell::get) > 0 || WAITS.with(|w| !w.borrow().is_empty())
}

/// Whether choices are being put on now.
pub(super) fn putting_on() -> bool {
    BUSY.with(Cell::get)
}

/// How many apps could not take the look chosen for them.
pub(super) fn missed() -> usize {
    MISSED.with(|m| m.borrow().len())
}

/// No app has a look of its own any more.
pub(super) fn forget_missed() {
    MISSED.with(|m| m.borrow_mut().clear());
}

fn shown() -> Option<Rc<Shown>> {
    SHOWN.with(|s| s.borrow().upgrade())
}

fn editing<T>(f: impl FnOnce(&Editing) -> T) -> Option<T> {
    STATE.with(|s| s.borrow().as_ref().map(f))
}

fn edit<T>(f: impl FnOnce(&mut Editing) -> T) -> Option<T> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}

/// From now on the preview shows `wall` in place of the wallpaper (none:
/// the wallpaper again).
pub fn use_wallpaper(wall: Option<Canvas>) {
    WALL.with(|w| *w.borrow_mut() = wall.map(Rc::new));
    WALLS.with(|w| *w.borrow_mut() = Walls::default());
}

/// From now on "Choose a picture" takes `path` in place of asking (none:
/// it asks again).
pub fn use_picture(path: Option<PathBuf>) {
    GIVEN.with(|g| *g.borrow_mut() = path);
}

/// From now on a paste takes `held` as what the clipboard holds (inside:
/// nothing); none: the clipboard again (tests: the user's is left alone).
pub fn use_clipboard(held: Option<Option<Given>>) {
    HELD.with(|h| *h.borrow_mut() = held);
}

/// The note under the picture's row, if any (tests).
#[must_use]
pub fn picture_note() -> Option<String> {
    let unread = editing(|e| e.unread)??;
    Some(unread_text(unread).to_owned())
}

/// The sheet is open (tests).
#[must_use]
pub fn is_open() -> bool {
    shown().is_some_and(|s| s.sheet.is_open())
}

/// The app it is open for, by name (tests).
#[must_use]
pub fn app_name() -> Option<String> {
    editing(|e| e.app.name.clone())
}

/// The tab chosen (tests).
#[must_use]
pub fn tab() -> Option<Tab> {
    editing(|e| e.tab)
}

/// The tabs (tests).
#[must_use]
pub fn tabs() -> Option<Tabs> {
    shown().map(|s| s.tabs.clone())
}

/// The scroll under the tabs (tests).
#[must_use]
pub fn scroll() -> Option<ScrollView> {
    shown().map(|s| s.scroll.clone())
}

/// What the app will wear (tests).
#[must_use]
pub fn choice() -> Option<Option<Choice>> {
    editing(Editing::choice)
}

/// The style's sliders: corners, border width, shadow, size, across,
/// down, turn (tests).
#[must_use]
pub fn sliders() -> Vec<Slider> {
    shown()
        .and_then(|s| {
            s.controls.as_ref().map(|c| {
                vec![
                    c.corners.clone(),
                    c.border_width.clone(),
                    c.shadow.clone(),
                    c.size.clone(),
                    c.across.clone(),
                    c.down.clone(),
                    c.turn.clone(),
                ]
            })
        })
        .unwrap_or_default()
}

/// The style's switches: border, the same size as the apps beside it
/// (tests).
#[must_use]
pub fn toggles() -> Vec<Toggle> {
    shown()
        .and_then(|s| {
            s.controls
                .as_ref()
                .map(|c| vec![c.border.clone(), c.matched.clone()])
        })
        .unwrap_or_default()
}

/// The style's lists: shape, fill, symbol colour (tests).
#[must_use]
pub fn selects() -> Vec<Select> {
    shown()
        .and_then(|s| {
            s.controls
                .as_ref()
                .map(|c| vec![c.shape.clone(), c.fill.clone(), c.colour.clone()])
        })
        .unwrap_or_default()
}

/// The preview's pixels (tests).
#[must_use]
pub fn preview_pixels() -> Option<Rc<Pixels>> {
    shown().and_then(|s| s.preview.pixels())
}

/// Closes the sheet: the app takes what was chosen (tests, "Done").
pub fn close() {
    if let Some(s) = shown() {
        let _ = s.sheet.close();
    }
}

/// VANTA's data folder, or the test place's.
pub(super) fn data() -> Option<PathBuf> {
    match super::apps_looks::place() {
        Some((dirs, _)) => Some(dirs.data),
        None => vanta_core::paths::data_dir(),
    }
}

/// The look every app wears, as saved.
fn every_look() -> vanta_core::app_look::AppLook {
    super::apps_looks::saved()
}

/// Opens the editor of `app`, in the settings window of `ui`.
pub(super) fn open(app: &App, ui: &Weak<vanta_ui::Ui>) {
    UI.with(|u| *u.borrow_mut() = ui.clone());
    // Another wallpaper than the one read is read again.
    let wall = crate::accent::background_stamp();
    WALLS.with(|w| {
        let mut w = w.borrow_mut();
        if w.of != wall {
            *w = Walls {
                of: wall,
                ..Walls::default()
            };
        }
    });
    let Some(data) = data() else {
        return;
    };
    let before = Choices::load(&data).get(&app.id).cloned();
    let (tab, own) = match &before {
        None => (Tab::Original, false),
        Some(Choice::Own) => (Tab::Original, true),
        Some(Choice::Styled(s)) => match s.source {
            Source::Own => (Tab::Style, false),
            Source::Library(_) => (Tab::Library, false),
            Source::Picture(_) => (Tab::Picture, false),
        },
    };
    let worn = |of: fn(&Source) -> bool| match &before {
        Some(Choice::Styled(s)) if of(&s.source) => Some(s.clone()),
        _ => None,
    };
    let style = worn(|s| matches!(s, Source::Own));
    let library = worn(|s| matches!(s, Source::Library(_)));
    let picture = worn(|s| matches!(s, Source::Picture(_)));
    let image = picture.as_ref().and_then(|p| match &p.source {
        Source::Picture(name) => app_choice::read_picture(&data, name).map(Rc::new),
        _ => None,
    });
    let worn_shape = library.as_ref().and_then(|l| match &l.source {
        Source::Library(shape) => Some(shape.clone()),
        _ => None,
    });
    // The shape worn, as kept on this PC (fetched again if it is not).
    let shape = worn_shape.as_ref().and_then(|s| {
        let svg = crate::iconify::kept_svg(&s.id)?;
        app_choice::shape(&svg, s.palette, READ).map(Rc::new)
    });
    super::apps_library::open(&app.name, worn_shape.as_ref().map(|s| s.id.clone()));
    let small = image.as_ref().map(|i| Rc::new(i.fitted(READ)));
    STATE.with(|s| {
        *s.borrow_mut() = Some(Editing {
            app: app.clone(),
            tab,
            before,
            own,
            has_picture: picture.is_some(),
            unread: None,
            picture: picture.unwrap_or_else(|| Styled {
                source: Source::Picture(String::new()),
                style: Style {
                    plate: Plate::Squircle,
                    fill: Fill::Solid(LIGHT_TILE),
                    scale: looks::SCALE,
                    ..Style::default()
                },
                ..Styled::default()
            }),
            style: style.unwrap_or_default(),
            has_shape: library.is_some(),
            library: library.unwrap_or_default(),
            shape,
            pane: Pane::Shapes,
            icon: None,
            image,
            small,
            part: Part::Plate,
            opened: false,
            to_top: false,
            brush: 0.04,
            every: None,
        });
    });
    read_icon(app);
    if let Some(s) = worn_shape.filter(|_| editing(|e| e.shape.is_none()).unwrap_or(false)) {
        fetch_shape(s);
    }
    super::apps::rebuild();
}

/// Fetches the shape worn, which is not kept on this PC, on a thread.
fn fetch_shape(shape: app_choice::Shape) {
    let Some(poster) = shown_ui().and_then(|u| u.poster().ok()) else {
        return;
    };
    let started = std::thread::Builder::new()
        .name("vanta-app-shape".into())
        .spawn(move || {
            let drawn = crate::iconify::svg(&shape.id)
                .ok()
                .and_then(|svg| app_choice::shape(&svg, shape.palette, READ));
            poster.post(move || {
                let fresh = edit(|e| {
                    let same = matches!(&e.library.source, Source::Library(s) if s.id == shape.id);
                    if same && e.shape.is_none() {
                        e.shape = drawn.map(Rc::new);
                    }
                    same
                })
                .unwrap_or(false);
                if fresh {
                    redraw();
                }
            });
        });
    if let Err(e) = started {
        crate::log::error("app editor", &e);
    }
}

/// `e`'s app wears the shape `hit`, `drawn`; whether it is its first.
fn wear_shape(e: &mut Editing, hit: &crate::iconify::Hit, drawn: Canvas) -> bool {
    let kept = match &e.library.source {
        Source::Library(s) => e.has_shape && s.palette == hit.palette,
        _ => false,
    };
    if !kept {
        e.library = Styled {
            style: first_shape_style(e.icon.as_deref(), hit.palette),
            ..Styled::default()
        };
    }
    e.library.source = Source::Library(app_choice::Shape {
        id: hit.id.clone(),
        palette: hit.palette,
        credit: hit.credit.clone().map(Box::new),
    });
    e.shape = Some(Rc::new(drawn));
    let first = !e.has_shape;
    e.has_shape = true;
    e.tab = Tab::Library;
    first
}

/// A shape of the library was chosen (`svg`, drawn): the app wears it.
/// Another shape keeps the style already chosen unless one carries its
/// own colours and the other does not (0.1.0's).
pub(super) fn take_shape(hit: &crate::iconify::Hit, svg: &str) {
    let Some(drawn) = app_choice::shape(svg, hit.palette, READ) else {
        return;
    };
    let Some(first) = edit(|e| wear_shape(e, hit, drawn)) else {
        return;
    };
    keep();
    super::apps_library::set_chosen(Some(hit.id.clone()));
    if first {
        // Its style can be set now.
        super::apps::rebuild();
    } else {
        redraw();
    }
}

/// A shape of the library's first style: white on the app's own colour, or
/// a logo in its own colours on a light plate (0.1.0's).
pub(super) fn first_shape_style(icon: Option<&Canvas>, palette: bool) -> Style {
    use crate::icon_art::canvas::srgb8;
    let fill = if palette {
        LOGO_TILE
    } else {
        icon.and_then(crate::icon_art::colour::dominant)
            .map_or(SHAPE_TILE, |c| c.map(srgb8))
    };
    Style {
        plate: Plate::Squircle,
        fill: Fill::Solid(fill),
        scale: looks::SCALE,
        ..Style::default()
    }
}

/// A logo's plate: light grey, as 0.1.0's.
const LOGO_TILE: [u8; 3] = [0xF5, 0xF5, 0xF7];
/// A shape's plate when the app's own colour is not known (0.1.0's).
const SHAPE_TILE: [u8; 3] = [0x58, 0x65, 0xF2];

/// A picture's plate at first: white, as a picture is mostly shown on.
const LIGHT_TILE: [u8; 3] = [0xFF, 0xFF, 0xFF];

/// Reads the app's own icon on a thread; Style's first style is made
/// from it ([`first_style`]) when the app had none.
fn read_icon(app: &App) {
    let Some(ui) = shown_ui() else {
        return;
    };
    let Ok(poster) = ui.poster() else {
        return;
    };
    let app = app.clone();
    let place = super::apps_looks::place();
    let started = std::thread::Builder::new()
        .name("vanta-app-editor".into())
        .spawn(move || {
            let _com = crate::desktop_icons::Com::new();
            let data = place
                .map(|(d, _)| d.data)
                .or_else(vanta_core::paths::data_dir);
            let entries = data
                .and_then(|d| {
                    let _held = vanta_core::ledger::lock();
                    vanta_core::ledger::Ledger::open(&d, &vanta_core::ledger::windows::Windows)
                        .ok()
                        .map(|b| b.entries().to_vec())
                })
                .unwrap_or_default();
            let icon = crate::app_wear::own_icon(&app, &entries, READ);
            let id = app.id.clone();
            poster.post(move || got_icon(&id, icon));
        });
    if let Err(e) = started {
        crate::log::error("app editor", &e);
    }
}

/// The UI the sheet is shown in.
fn shown_ui() -> Option<Rc<vanta_ui::Ui>> {
    UI.with(|u| u.borrow().upgrade())
}

thread_local! {
    static UI: RefCell<Weak<vanta_ui::Ui>> = RefCell::default();
}

/// The app's own icon was read.
fn got_icon(id: &str, icon: Option<Canvas>) {
    let fresh = edit(|e| {
        if e.app.id != id {
            return false;
        }
        let icon = icon.map(Rc::new);
        if let Some(i) = &icon {
            let first = e.style == Styled::default();
            if first {
                e.style = Styled {
                    style: first_style(i),
                    ..Styled::default()
                };
            }
            let look = every_look();
            e.every = looks::draw(i, look, windows_dark(), READ).map(Rc::new);
        }
        e.icon = icon;
        true
    })
    .unwrap_or(false);
    if fresh {
        super::apps::rebuild();
    }
}

/// Style's first style for an app's own icon: the look every app wears on
/// it, else a squircle filled from the icon with the symbol at the looks'
/// size.
fn first_style(icon: &Canvas) -> Style {
    let look = every_look();
    let parts = looks::split(icon);
    looks::style(look.look.resolved(windows_dark()), look.tint, &parts).unwrap_or(Style {
        plate: Plate::Squircle,
        fill: Fill::Auto,
        scale: looks::SCALE,
        ..Style::default()
    })
}

fn windows_dark() -> bool {
    super::bar::system_theme() == vanta_ui::tokens::Theme::Dark
}

/// The icon as the app will wear it, `side` pixels; none while its own
/// icon is not read.
fn worn(e: &Editing, side: u32) -> Option<Canvas> {
    match e.choice() {
        None => {
            let own = e.icon.as_ref()?;
            Some(match &e.every {
                Some(look) => look.resized(side, side),
                None => own.resized(side, side),
            })
        }
        Some(Choice::Own) => Some(e.icon.as_ref()?.resized(side, side)),
        Some(Choice::Styled(s)) => {
            let glyph = match s.source {
                Source::Own => app_choice::glyph(&s, e.icon.as_deref(), None)?,
                Source::Library(_) => app_choice::glyph(&s, None, e.shape.as_deref())?,
                Source::Picture(_) => app_choice::glyph(&s, None, e.small.as_deref())?,
            };
            Some(app_choice::draw(&glyph, &s, side))
        }
    }
}

/// The preview's picture now.
fn preview_now(scale: f32, rtl: bool) -> Option<Rc<Pixels>> {
    let px = |dip: f32| (dip * scale).round() as u32;
    let width = px(apps_editor_width());
    let height = width * 9 / 16;
    let at = Stage {
        width,
        height,
        bar: px(TASKBAR),
        button: px(BAR_BUTTON),
        radius: radius::XL * scale,
        rtl,
        light_bar: !windows_dark(),
    };
    let (big, small) = STATE.with(|s| {
        let s = s.borrow();
        let e = s.as_ref()?;
        Some((worn(e, px(DESK_ICON))?, worn(e, px(BAR_ICON))?))
    })?;
    let look = every_look();
    let dark = windows_dark();
    let beside: Vec<Canvas> = BESIDE
        .iter()
        .filter_map(|&i| {
            let own = looks::sample(i, READ)?;
            Some(
                looks::draw(&own, look, dark, px(BAR_ICON))
                    .unwrap_or_else(|| own.resized(px(BAR_ICON), px(BAR_ICON))),
            )
        })
        .collect();
    let [a, b] = [beside.first()?, beside.get(1)?];
    let (dw, dh) = at.desk();
    let wall = wallpaper(dw, dh);
    let c = edit::preview(&big, &small, [a, b], wall.as_deref(), wall_colour(), at);
    Some(Rc::new(Pixels {
        width: c.width,
        height: c.height,
        bgra: c.to_bgra8_premultiplied(),
    }))
}

/// Windows' desktop colour, for a desktop without a picture.
fn wall_colour() -> [u8; 3] {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Control Panel\Colors")
        .and_then(|k| k.get_value::<String, _>("Background"))
        .ok()
        .and_then(|t| {
            let v: Vec<u8> = t
                .split_whitespace()
                .filter_map(|n| n.parse().ok())
                .collect();
            (v.len() == 3).then(|| [v[0], v[1], v[2]])
        })
        .unwrap_or(edit::DARK_DESK)
}

/// The wallpaper's middle, `w` × `h` pixels: covering it, as Windows'
/// "Fill" does.
fn wallpaper(w: u32, h: u32) -> Option<Rc<Canvas>> {
    if let Some(c) = WALLS.with(|m| m.borrow().by_size.get(&(w, h)).cloned()) {
        return c;
    }
    let Some(given) = WALL.with(|g| g.borrow().clone()) else {
        // Windows' own colour until it is read.
        ask_wallpaper(w, h);
        return None;
    };
    let made = Rc::new(cover(&given, w, h));
    WALLS.with(|m| {
        let mut m = m.borrow_mut();
        m.by_size.insert((w, h), Some(Rc::clone(&made)));
    });
    Some(made)
}

/// Reads Windows' wallpaper on a thread (a screen's picture is large): the
/// preview is drawn again with it.
fn ask_wallpaper(w: u32, h: u32) {
    let Some(poster) = shown_ui().and_then(|u| u.poster().ok()) else {
        return;
    };
    let of = WALLS.with(|m| {
        let mut m = m.borrow_mut();
        m.by_size.insert((w, h), None);
        m.of.clone()
    });
    let started = std::thread::Builder::new()
        .name("vanta-app-wallpaper".into())
        .spawn(move || {
            let read = read_wallpaper(w, h);
            poster.post(move || {
                let Some(read) = read else {
                    return;
                };
                let same = WALLS.with(|m| {
                    let mut m = m.borrow_mut();
                    let same = m.of == of;
                    if same {
                        m.by_size.insert((w, h), Some(Rc::new(read)));
                    }
                    same
                });
                if same {
                    redraw();
                }
            });
        });
    if let Err(e) = started {
        crate::log::error("app editor", &e);
    }
}

/// `c` cut to `w` × `h`'s shape about its middle and made that size.
fn cover(c: &Canvas, w: u32, h: u32) -> Canvas {
    let (cw, ch) = (c.width as f32, c.height as f32);
    let k = (w as f32 / cw).max(h as f32 / ch);
    let (tw, th) = ((w as f32 / k).round() as u32, (h as f32 / k).round() as u32);
    let x0 = (c.width.saturating_sub(tw)) / 2;
    let y0 = (c.height.saturating_sub(th)) / 2;
    c.crop([x0, y0, x0 + tw.min(c.width), y0 + th.min(c.height)])
        .resized(w, h)
}

/// Windows' wallpaper's middle, small before it is made a canvas. Slow:
/// call it off the UI thread.
fn read_wallpaper(w: u32, h: u32) -> Option<Canvas> {
    let file = crate::accent::background_file()?;
    let picture = crate::desktop_copy::opened(std::path::Path::new(&file)).ok()?;
    let (pw, ph) = (picture.width() as f32, picture.height() as f32);
    let k = (w as f32 / pw).max(h as f32 / ph);
    let (tw, th) = ((w as f32 / k) as u32, (h as f32 / k) as u32);
    let x0 = (picture.width().saturating_sub(tw)) / 2;
    let y0 = (picture.height().saturating_sub(th)) / 2;
    let part = picture.crop_imm(x0, y0, tw.max(1), th.max(1));
    let small = part.thumbnail(w * 2, h * 2).to_rgba8();
    Canvas::from_rgba8(small.width(), small.height(), small.as_raw()).map(|c| c.resized(w, h))
}

/// Draws the preview again.
fn redraw() {
    let Some(s) = shown() else {
        return;
    };
    let _ = s.preview.set_pixels(preview_now(s.scale, s.rtl));
    if let Some(eraser) = &s.eraser {
        eraser.redraw();
    }
}

/// A control changed the style the controls show: drawn again and kept.
fn change(f: impl FnOnce(&mut Styled)) {
    changing(f);
    keep();
}

/// A slider or the colour picker is on its way: drawn again, and kept once
/// it is let go.
fn changing(f: impl FnOnce(&mut Styled)) {
    edit(|e| f(e.styled_mut()));
    enable();
    redraw();
}

/// Keeps what is chosen in the choices' file.
fn keep() {
    let (Some(data), Some((id, choice))) = (data(), editing(|e| (e.app.id.clone(), e.choice())))
    else {
        return;
    };
    let mut all = Choices::load(&data);
    match choice {
        Some(c) => {
            all.0.insert(id, c);
        }
        None => {
            all.0.remove(&id);
        }
    }
    if let Err(e) = all.save(&data) {
        super::toasts::unsaved("app editor", &e);
    }
}

/// The controls that do something for the style now are enabled.
fn enable() {
    let (Some(s), Some(styled)) = (shown(), editing(|e| e.styled().clone())) else {
        return;
    };
    let Some(c) = &s.controls else {
        return;
    };
    let sized = size_shows(&styled);
    let _ = c.size.set_enabled(sized);
    let _ = c.size_row.set_enabled(sized);
    let words = tr(about_size(sized));
    let _ = c.size_row.set_text(tr("Size"), Some(words));
    let st = styled.style;
    let plate = st.plate != Plate::None;
    let _ = c.corners.set_enabled(matches!(st.plate, Plate::Radius(_)));
    let _ = c.fill.set_enabled(plate);
    let _ = c.border.set_enabled(plate);
    let _ = c.border_width.set_enabled(plate && st.border.is_some());
    let _ = c.shadow.set_enabled(plate && st.fill != Fill::None);
    let parts = [
        plate && matches!(st.fill, Fill::Solid(_) | Fill::Gradient(..)),
        st.colour != GlyphColour::Original,
        plate && st.border.is_some(),
    ];
    for (i, on) in parts.iter().enumerate() {
        let _ = c.part.set_enabled(i, *on);
    }
    let part = editing(|e| e.part).unwrap_or_default();
    let at = PARTS.iter().position(|(p, _)| *p == part).unwrap_or(0);
    let _ = c.swatches.set_enabled(parts[at]);
    let _ = c.picker.set_enabled(parts[at]);
}

/// Whether the symbol's size shows in the icon: made as large as the apps
/// beside it, a symbol with nothing behind it or round it is that size
/// whatever its own.
fn size_shows(s: &Styled) -> bool {
    let st = &s.style;
    let around = st.plate != Plate::None && (st.fill != Fill::None || st.border.is_some());
    s.size.is_none() || around
}

/// What the Size row says, its slider working (`shows`) or not.
fn about_size(shows: bool) -> &'static str {
    if shows {
        "How large the symbol is"
    } else {
        "“Same size as the apps beside it” is on. Turn it off, or choose a shape and a fill."
    }
}

/// Whether `part` of `style` has a colour of its own (a plate filled with
/// one, a symbol in one, a border).
fn has_colour(style: &Style, part: Part) -> bool {
    match part {
        Part::Plate => matches!(style.fill, Fill::Solid(_) | Fill::Gradient(..)),
        Part::Symbol => style.colour != GlyphColour::Original,
        Part::Border => style.border.is_some(),
    }
}

/// The swatch of `part`'s colour, when it has one and a swatch shows it.
fn swatch_of(style: &Style, part: Part) -> Option<usize> {
    let c = part_colour(style, part);
    has_colour(style, part)
        .then(|| quick().iter().position(|(q, _)| *q == c))
        .flatten()
}

/// The colour the picker shows for `part` of `style`.
fn part_colour(style: &Style, part: Part) -> [u8; 3] {
    match part {
        Part::Plate => match style.fill {
            Fill::Solid(c) | Fill::Gradient(c, _) => c,
            _ => LIGHT_TILE,
        },
        Part::Symbol => match style.colour {
            GlyphColour::Mono(c) | GlyphColour::Duotone(_, c) => c,
            GlyphColour::Original => LIGHT_TILE,
        },
        Part::Border => style
            .border
            .map_or(LIGHT_TILE, |b| [b.colour[0], b.colour[1], b.colour[2]]),
    }
}

/// `style` with `part`'s colour `c`.
fn set_part(style: &mut Style, part: Part, c: [u8; 3]) {
    match part {
        Part::Plate => {
            style.fill = match style.fill {
                Fill::Gradient(..) => Fill::Gradient(c, darker(c)),
                _ => Fill::Solid(c),
            }
        }
        Part::Symbol => {
            style.colour = match style.colour {
                GlyphColour::Duotone(..) => GlyphColour::Duotone(shade(c), c),
                _ => GlyphColour::Mono(c),
            }
        }
        Part::Border => {
            if let Some(b) = &mut style.border {
                b.colour = [c[0], c[1], c[2], 0xFF];
            }
        }
    }
}

fn darker(c: [u8; 3]) -> [u8; 3] {
    use crate::icon_art::canvas::{linear_rgb, srgb8};
    let d = crate::icon_art::colour::lighter(linear_rgb(c), -GRADIENT);
    [srgb8(d[0]), srgb8(d[1]), srgb8(d[2])]
}

fn shade(c: [u8; 3]) -> [u8; 3] {
    c.map(|v| (f32::from(v) * SHADE).round() as u8)
}

fn to_colour(c: [u8; 3]) -> Color {
    Color {
        r: f32::from(c[0]) / 255.0,
        g: f32::from(c[1]) / 255.0,
        b: f32::from(c[2]) / 255.0,
        a: 1.0,
    }
}

fn from_colour(c: Color) -> [u8; 3] {
    [c.r, c.g, c.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The quick colours: the accents, white.
fn quick() -> Vec<([u8; 3], &'static str)> {
    let names = ["Violet", "Blue", "Teal", "Green", "Amber", "Orange", "Pink"];
    ACCENT_PRESETS
        .iter()
        .zip(names)
        .map(|(c, n)| (from_colour(*c), n))
        .chain(QUICK)
        .collect()
}

/// Which shape `plate` is in the list.
fn shape_at(plate: Plate) -> usize {
    match plate {
        Plate::None => 0,
        Plate::Squircle => 1,
        Plate::Rounded => 2,
        Plate::Circle => 3,
        Plate::Hex => 4,
        Plate::Radius(_) => 5,
    }
}

fn fill_at(fill: Fill) -> usize {
    match fill {
        Fill::None => 0,
        Fill::Solid(_) => 1,
        Fill::Gradient(..) => 2,
        Fill::Glass(g) => 3 + Glass::ALL.iter().position(|x| *x == g).unwrap_or(0),
        Fill::Auto => 8,
    }
}

fn colour_at(c: GlyphColour) -> usize {
    match c {
        GlyphColour::Original => 0,
        GlyphColour::Mono(_) => 1,
        GlyphColour::Duotone(..) => 2,
    }
}

/// Builds the sheet when an app is being edited.
pub(super) fn build(b: &mut Builder) -> Result<()> {
    let Some((name, tab, part)) = editing(|e| (e.app.name.clone(), e.tab, e.part)) else {
        SHOWN.with(|s| *s.borrow_mut() = Weak::new());
        return Ok(());
    };
    let cx = Rc::clone(b.cx());
    UI.with(|u| *u.borrow_mut() = Rc::downgrade(&cx.ui));
    let rtl = cx.direction == vanta_ui::layout::Direction::Rtl;
    let content = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            flex: 1.0,
            align: Some((Align::Stretch, Align::Stretch)),
            ..Props::default()
        },
    );

    // The app's name and the way out.
    let head = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(content, head);
    let title = Label::new(&cx, b.tree(), &name, Type::TITLE, TEXT_PRIMARY).heading();
    b.tree().set_props(
        title.node(),
        Props {
            flex: 1.0,
            ..Props::default()
        },
    );
    b.tree().append(head, title.node());
    b.still(title);
    let close = IconButton::new(&cx, b.tree(), Icon::X, tr("Close"), Variant::Ghost)?;
    b.tree().append(head, close.node());

    // The preview.
    let width = apps_editor_width();
    let preview = Picture::sized(&cx, b.tree(), width, width * 9.0 / 16.0);
    b.tree().append(content, preview.node());
    preview.set_pixels(preview_now(cx.scale, rtl))?;

    // The four ways.
    let names: Vec<&str> = TABS.iter().map(|(_, n)| tr(n)).collect();
    let at = TABS.iter().position(|(t, _)| *t == tab).unwrap_or(0);
    let tabs = Tabs::new(&cx, b.tree(), tr("How the icon is made"), &names, at)?;
    b.tree().append(content, tabs.node());
    tabs.on_change(|i| {
        let Some(&(tab, _)) = TABS.get(i) else {
            return;
        };
        edit(|e| {
            e.tab = tab;
            e.to_top = true;
            e.unread = None;
        });
        keep();
        super::apps::rebuild();
    });

    // Library: its shapes, or the style of the one chosen.
    let (has_shape, pane) = editing(|e| (e.has_shape, e.pane)).unwrap_or_default();
    let pane = if has_shape { pane } else { Pane::Shapes };
    if tab == Tab::Library {
        let names: Vec<&str> = PANES.iter().map(|(_, n)| tr(n)).collect();
        let at = PANES.iter().position(|(p, _)| *p == pane).unwrap_or(0);
        let panes = Segmented::new(&cx, b.tree(), tr("Library"), &names, at)?;
        panes.set_enabled(1, has_shape)?;
        b.tree()
            .set_props(panes.node(), Props::aligned(Align::Center, Align::Start));
        b.tree().append(content, panes.node());
        panes.on_change(|i| {
            if let Some(&(pane, _)) = PANES.get(i) {
                edit(|e| {
                    e.pane = pane;
                    e.to_top = true;
                });
                super::apps::rebuild();
            }
        });
        b.live(panes);
    }
    let mut controls = None;
    let mut eraser = None;
    let shapes = tab == Tab::Library && pane == Pane::Shapes;
    let scroll = if shapes {
        // The grid scrolls by itself, under the search.
        super::apps_library::build(b, content)?
    } else {
        // The tab's controls, scrolling under the rest.
        let body = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[4])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        let scroll = ScrollView::new(&cx, b.tree(), body, tr("Options"))?;
        b.tree().set_props(
            scroll.node(),
            Props {
                flex: 1.0,
                ..Props::default()
            },
        );
        b.tree().append(content, scroll.node());
        match tab {
            Tab::Original => original(b, body)?,
            Tab::Style | Tab::Library => controls = Some(style_controls(b, body, part)?),
            Tab::Picture => {
                eraser = picture_controls(b, body)?;
                controls = Some(style_controls(b, body, part)?);
            }
        }
        scroll
    };

    // Done, at the foot.
    let foot = b.tree().add(
        Kind::Stack(Stack::row().align(Align::Center)),
        Props {
            align: Some((Align::End, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(content, foot);
    let done = Button::new(&cx, b.tree(), tr("Done"), Variant::Primary)?;
    b.tree().append(foot, done.node());

    let layer = b.layer().clone();
    let sheet = Sheet::new(&cx, &layer, b.tree(), content, &name)?;
    b.floating(sheet.clone());
    let s = sheet.clone();
    done.on_invoke(move || {
        let _ = s.close();
    });
    let s = sheet.clone();
    close.on_invoke(move || {
        let _ = s.close();
    });
    sheet.on_close(closed);
    let close_node = close.node();
    b.live(close);
    b.live(done);
    b.live(tabs.clone());
    if !shapes {
        // The grid's is shown with the grid.
        b.live(scroll.clone());
    }
    b.still(preview.clone());
    let shown = Rc::new(Shown {
        sheet,
        preview,
        close: close_node,
        tabs,
        scroll,
        controls,
        eraser,
        scale: cx.scale,
        rtl,
    });
    b.keep(Rc::clone(&shown) as Rc<dyn std::any::Any>);
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&shown));
    enable();
    Ok(())
}

/// The sheet's content width, DIP.
#[must_use]
pub fn apps_editor_width() -> f32 {
    vanta_ui::tokens::widget::SHEET - 2.0 * space::CARD_PADDING
}

/// The window was built: the sheet opens in it, at once when it was open.
pub(super) fn wire(window: &Window) {
    let s = shown();
    accept_drops(window.hwnd(), s.is_some());
    let Some(s) = s else {
        return;
    };
    let opened = edit(|e| std::mem::replace(&mut e.opened, true)).unwrap_or(true);
    if edit(|e| std::mem::take(&mut e.to_top)).unwrap_or(false) {
        s.scroll.scroll_to((0.0, 0.0), false);
    }
    if opened {
        s.sheet.open_still(window, None);
    } else {
        s.sheet.open(window, Some(s.close), false);
    }
}

/// The sheet closed: the app takes what was chosen.
fn closed() {
    let Some(e) = STATE.with(|s| s.borrow_mut().take()) else {
        return;
    };
    accept_drops(HOST.with(Cell::get), false);
    SHOWN.with(|s| *s.borrow_mut() = Weak::new());
    let awaited = super::apps_library::awaited();
    super::apps_library::close();
    match awaited {
        Some(hit) => wait_for(e, hit),
        None => finish(e),
    }
}

/// The settings window was closed with the sheet in it: it closes too, and
/// the app takes what was chosen.
pub(super) fn left() {
    if editing(|_| ()).is_some() {
        close();
        // A sheet that did not stand yet tells nothing as it closes.
        closed();
    }
}

/// The settings window is about to be made: a sheet that stood in the last
/// one went with it.
pub(super) fn fresh() {
    if editing(|e| e.opened).unwrap_or(false) {
        closed();
    }
}

/// `e` was closed before the shape chosen in it, `hit`, had come: it is
/// fetched on a thread, and the app takes it then.
fn wait_for(e: Editing, hit: crate::iconify::Hit) {
    let ui = shown_ui().or_else(vanta_ui::Ui::current);
    let Some(poster) = ui.and_then(|u| u.poster().ok()) else {
        finish(e);
        return;
    };
    let (id, app) = (e.app.id.clone(), e.app.id.clone());
    LEFT.with(|l| l.borrow_mut().insert(id.clone(), e));
    READING.with(|r| r.set(r.get() + 1));
    let started = std::thread::Builder::new()
        .name("vanta-app-shape".into())
        .spawn(move || {
            let svg = crate::iconify::svg(&hit.id).ok();
            poster.post(move || came(&id, Some((hit, svg))));
        });
    if let Err(e) = started {
        crate::log::error("app editor", &e);
        came(&app, None);
    }
}

/// The shape the closed editor of `app` waited for came, or cannot.
fn came(app: &str, shape: Option<(crate::iconify::Hit, Option<String>)>) {
    READING.with(|r| r.set(r.get().saturating_sub(1)));
    let Some(mut e) = LEFT.with(|l| l.borrow_mut().remove(app)) else {
        return;
    };
    let Some((hit, svg)) = shape.and_then(|(hit, svg)| Some((hit, svg?))) else {
        finish(e);
        return;
    };
    if editing(|now| now.app.id == app).unwrap_or(false) {
        // Its editor is open again: the shape is seen there.
        finish(e);
        take_shape(&hit, &svg);
        return;
    }
    if let Some(drawn) = app_choice::shape(&svg, hit.palette, READ) {
        wear_shape(&mut e, &hit, drawn);
    }
    finish(e);
}

/// The app takes what was chosen in `e`.
fn finish(e: Editing) {
    let now = e.choice();
    let missed = MISSED.with(|m| m.borrow().contains(&e.app.id));
    if now == e.before && !missed {
        return;
    }
    keep_as(&e.app, now.as_ref());
    let ui = UI.with(|u| u.borrow().clone());
    put_on_all(&ui, vec![(e.app, now, e.image.map(|i| (*i).clone()))]);
}

/// Keeps `choice` for `app`.
fn keep_as(app: &App, choice: Option<&Choice>) {
    let Some(data) = data() else {
        return;
    };
    let mut all = Choices::load(&data);
    match choice {
        Some(c) => {
            all.0.insert(app.id.clone(), c.clone());
        }
        None => {
            all.0.remove(&app.id);
        }
    }
    if let Err(e) = all.save(&data) {
        super::toasts::unsaved("app editor", &e);
    }
}

/// An app, its choice, and its picture when it is not kept yet.
type Dressed = (App, Option<Choice>, Option<Canvas>);

/// What one step puts on ([`put_on_every`]).
struct Batch {
    every: Option<vanta_core::app_look::AppLook>,
    list: Vec<Dressed>,
}

/// Puts each choice on its app (its picture given when it is not kept
/// yet) on a thread, through one system (one prompt): the list is read
/// again after.
pub(super) fn put_on_all(ui: &Weak<vanta_ui::Ui>, list: Vec<Dressed>) {
    put_on_every(ui, None, list);
}

/// [`put_on_all`], `every` first: the look for every app put on every app
/// with no choice of its own (an icon pack, Restore all originals), in the
/// same step.
pub(super) fn put_on_every(
    ui: &Weak<vanta_ui::Ui>,
    every: Option<vanta_core::app_look::AppLook>,
    list: Vec<Dressed>,
) {
    let place = super::apps_looks::place();
    if place.is_none() && super::apps::reads_test_folders() {
        crate::log::error("app editor", &"test shortcuts shown, no test place");
        return;
    }
    // The look for every app would go over a choice made while it is put
    // on: after it.
    if putting_on() || super::apps_looks::putting_on() {
        WAITS.with(|w| w.borrow_mut().push_back(Batch { every, list }));
        return;
    }
    let Some(ui) = ui.upgrade().or_else(vanta_ui::Ui::current) else {
        return;
    };
    let Ok(poster) = ui.poster() else {
        return;
    };
    let look = every_look();
    let dark = windows_dark();
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("vanta.exe"));
    BUSY.with(|b| b.set(true));
    let started = std::thread::Builder::new()
        .name("vanta-app-editor".into())
        .spawn(move || {
            let _com = crate::desktop_icons::Com::new();
            let test = place.is_some();
            let (dirs, folders) = match place {
                Some(p) => p,
                None => match crate::app_apply::Dirs::this_pc() {
                    Some(d) => (d, Folders::this_pc()),
                    None => {
                        poster.post(|| finished(&[], &[]));
                        return;
                    }
                },
            };
            let mut windows = vanta_core::ledger::windows::Windows;
            let mut elevated;
            let sys: &mut dyn vanta_core::ledger::System = if test {
                &mut windows
            } else {
                elevated = crate::elevated::AppSystem::new(&exe, &dirs.data);
                &mut elevated
            };
            // Each app is put on whatever the one before it did; those
            // that could not take it are told.
            let mut failed: Vec<(String, String)> = Vec::new();
            let mut worn = None;
            if let Some(look) = every {
                let apps = crate::app_list::scan(&folders);
                let done =
                    crate::app_wear::wear(sys, &dirs, &folders, &apps, look, dark, &|_, _| {});
                for (name, why) in &done.failed {
                    failed.push((String::new(), format!("{name}: {why}")));
                }
                worn = Some((look, done));
            }
            for (app, choice, image) in &list {
                let done = wear_one(
                    sys,
                    &dirs,
                    &folders,
                    app,
                    choice.as_ref(),
                    image.as_ref(),
                    look,
                    dark,
                );
                if let Err(why) = done {
                    failed.push((app.id.clone(), format!("{}: {why}", app.name)));
                }
            }
            let tried: Vec<String> = list.iter().map(|(app, ..)| app.id.clone()).collect();
            poster.post(move || {
                if let Some((look, done)) = worn {
                    super::apps_looks::worn(look, dark, done);
                }
                finished(&tried, &failed);
            });
        });
    if let Err(e) = started {
        BUSY.with(|b| b.set(false));
        crate::log::error("app editor", &e);
    }
}

/// Puts `choice` on `app`: its own icon, the look for every app, or its
/// style. Blocks; with COM.
#[allow(clippy::too_many_arguments)]
fn wear_one(
    sys: &mut dyn vanta_core::ledger::System,
    dirs: &crate::app_apply::Dirs,
    folders: &Folders,
    app: &App,
    choice: Option<&Choice>,
    image: Option<&Canvas>,
    look: vanta_core::app_look::AppLook,
    dark: bool,
) -> std::result::Result<(), String> {
    match choice {
        Some(Choice::Own) => crate::app_apply::restore(sys, dirs, folders, app),
        None if look.key(dark).is_none() => crate::app_apply::restore(sys, dirs, folders, app),
        None => {
            let done = crate::app_wear::wear(
                sys,
                dirs,
                folders,
                std::slice::from_ref(app),
                look,
                dark,
                &|_, _| {},
            );
            // Everyone's shortcuts left as they were: tried again like one
            // that failed.
            match done.failed.first().or(done.shared_kept.first()) {
                Some((_, why)) => Err(why.clone()),
                None => Ok(()),
            }
        }
        Some(Choice::Styled(s)) => {
            let glyph = match &s.source {
                Source::Own => {
                    let entries = {
                        let _held = vanta_core::ledger::lock();
                        vanta_core::ledger::Ledger::open(&dirs.data, sys)?
                            .entries()
                            .to_vec()
                    };
                    let own = crate::app_wear::own_icon(app, &entries, READ)
                        .ok_or_else(|| "its icon cannot be read".to_owned())?;
                    app_choice::glyph(s, Some(&own), None)
                }
                Source::Library(shape) => {
                    let svg = crate::iconify::svg(&shape.id)
                        .map_err(|_| "its shape cannot be had".to_owned())?;
                    let drawn = app_choice::shape(&svg, shape.palette, crate::icon_art::MASTER);
                    app_choice::glyph(s, None, drawn.as_ref())
                }
                Source::Picture(name) => {
                    let picture = match image {
                        Some(i) => Some(i.clone()),
                        None => app_choice::read_picture(&dirs.data, name),
                    };
                    app_choice::glyph(s, None, picture.as_ref())
                }
            }
            .ok_or_else(|| "nothing to draw".to_owned())?;
            let ico = app_choice::ico(&glyph, s);
            let done = crate::app_apply::apply(sys, dirs, folders, app, &s.key(), &ico)?;
            done.shared_kept.map_or(Ok(()), Err)
        }
    }
}

/// What waits is put on, if anything does. Whether it goes on now.
pub(super) fn go_on() -> bool {
    while let Some(next) = WAITS.with(|w| w.borrow_mut().pop_front()) {
        let ui = UI.with(|u| u.borrow().clone());
        put_on_every(&ui, next.every, next.list);
        if putting_on() {
            return true;
        }
    }
    false
}

/// The apps `tried` took their choices, but those that `failed` (each by
/// its id, none for one of the look for every app, with why): the list is
/// read again.
fn finished(tried: &[String], failed: &[(String, String)]) {
    BUSY.with(|b| b.set(false));
    MISSED.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|id| !tried.contains(id));
        let own = failed.iter().map(|(id, _)| id).filter(|id| !id.is_empty());
        m.extend(own.cloned());
    });
    if !failed.is_empty() {
        let why: Vec<&str> = failed.iter().map(|(_, why)| why.as_str()).collect();
        crate::log::error("app editor", &why.join("; "));
    }
    super::apps_packs::put_on(failed.len());
    super::changed::elsewhere();
    if !go_on() {
        super::apps_looks::go_on();
    }
    super::apps::read_again();
    super::apps::rebuild();
}

/// Original's controls: the look every app wears, or its own icon.
fn original(b: &mut Builder, body: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let own = editing(|e| e.own).unwrap_or(false);
    let words = Label::new(
        &cx,
        b.tree(),
        tr("The look every app wears, or the app's own icon whatever the others wear."),
        Type::BODY,
        TEXT_SECONDARY,
    );
    b.tree().append(body, words.node());
    b.still(words);
    let options = [tr("Same as all apps"), tr("Its own icon")];
    let radios = RadioGroup::new(
        &cx,
        b.tree(),
        tr("Original"),
        &options,
        Some(usize::from(own)),
    )?;
    b.tree().append(body, radios.node());
    radios.on_change(|i| {
        edit(|e| e.own = i == 1);
        keep();
        redraw();
    });
    b.live(radios);
    Ok(())
}

/// Your image's controls: the picture, its background; `Some` eraser once
/// there is a picture.
fn picture_controls(b: &mut Builder, body: NodeId) -> Result<Option<Eraser>> {
    let cx = Rc::clone(b.cx());
    let (has, cut, brush) = editing(|e| (e.has_picture, e.picture.cut.clone(), e.brush))
        .unwrap_or((false, Cut::default(), 0.04));
    let choose = Button::new(
        &cx,
        b.tree(),
        if has {
            tr("Choose another picture…")
        } else {
            tr("Choose a picture…")
        },
        Variant::Secondary,
    )?;
    choose.on_invoke(pick);
    let picture_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Picture"),
        None,
        Trailing::Control(choose.node()),
    )?
    .noted(b.tree(), None)?;
    b.live(choose);
    let paste_button = Button::new(&cx, b.tree(), tr("Paste"), Variant::Secondary)?;
    paste_button.on_invoke(paste);
    let paste_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("From the clipboard"),
        Some(tr("Or drop a file on this window")),
        Trailing::Control(paste_button.node()),
    )?
    .noted(b.tree(), None)?;
    b.live(paste_button);
    // A picture looked for in vain: said under the row it came from.
    let unread = editing(|e| e.unread).flatten();
    for (row, from) in [
        (&picture_row, Unread::File),
        (&paste_row, Unread::Clipboard),
    ] {
        let note = unread.filter(|&u| u == from).map(|u| Note {
            level: Level::Warn,
            text: unread_text(u).to_owned(),
        });
        row.set_note(b.tree(), note, false)?;
    }

    let remove = Toggle::new(&cx, b.tree(), "")?.on(cut.background.is_some());
    let remove_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Remove the background"),
        Some(tr("Clears the colour round its edges")),
        Trailing::Toggle(remove.clone()),
    )?;
    remove_row.set_enabled(has)?;
    remove.on_change(|on| {
        change(|s| {
            s.cut.background = on.then_some(DEFAULT_TOLERANCE);
        });
        if let Some(c) = shown().and_then(|s| s.eraser_tolerance()) {
            let _ = c.set_enabled(on);
        }
    });
    let tolerance = Slider::new(
        &cx,
        b.tree(),
        tr("Tolerance"),
        Range {
            min: 0.0,
            max: 100.0,
            value: f64::from((cut.background.unwrap_or(DEFAULT_TOLERANCE) * 100.0).round()),
            step: 1.0,
        },
    )?
    .width(b.tree(), SLIDER)
    .format(super::overview::percent);
    tolerance.set_enabled(has && cut.background.is_some())?;
    tolerance.on_change(|v| {
        changing(|s| {
            if s.cut.background.is_some() {
                s.cut.background = Some(v as f32 / 100.0);
            }
        });
    });
    tolerance.on_settle(|_| keep());
    let tolerance_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Tolerance"),
        None,
        Trailing::Control(tolerance.node()),
    )?;
    let brush_slider = Slider::new(
        &cx,
        b.tree(),
        tr("Brush size"),
        Range {
            min: 1.0,
            max: 20.0,
            value: f64::from((brush * 100.0).round()),
            step: 1.0,
        },
    )?
    .width(b.tree(), SLIDER)
    .format(super::overview::percent);
    brush_slider.set_enabled(has)?;
    brush_slider.on_change(|v| {
        edit(|e| e.brush = v as f32 / 100.0);
    });
    let brush_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Brush size"),
        None,
        Trailing::Control(brush_slider.node()),
    )?;
    let again = Button::new(&cx, b.tree(), tr("Start again"), Variant::Secondary)?;
    again.set_enabled(has && !cut.dabs.is_empty())?;
    again.on_invoke(|| change(|s| s.cut.dabs.clear()));
    let again_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Erased by hand"),
        Some(tr("Brings back what the brush took")),
        Trailing::Control(again.node()),
    )?;
    let group = SettingGroup::new(
        &cx,
        b.tree(),
        tr("Your image"),
        vec![picture_row, paste_row, remove_row, tolerance_row],
    )?;
    b.tree().append(body, group.node());
    b.live(group);
    b.live(tolerance.clone());
    let brush = SettingGroup::new(
        &cx,
        b.tree(),
        tr("Erased by hand"),
        vec![brush_row, again_row],
    )?;
    b.live(brush_slider);
    b.live(again.clone());
    if !has {
        b.tree().append(body, brush.node());
        b.live(brush);
        return Ok(None);
    }
    let eraser = Eraser::new(&cx, b.tree(), tr("Erase by hand"), again, tolerance);
    b.tree().append(body, eraser.node());
    b.live(eraser.clone());
    let words = Label::new(
        &cx,
        b.tree(),
        tr("Drag over the picture to erase what is left"),
        Type::CAPTION,
        TEXT_SECONDARY,
    );
    b.tree()
        .set_props(words.node(), Props::aligned(Align::Center, Align::Start));
    b.tree().append(body, words.node());
    b.still(words);
    b.tree().append(body, brush.node());
    b.live(brush);
    eraser.redraw();
    Ok(Some(eraser))
}

/// A tolerance at first (`decisions.md`).
const DEFAULT_TOLERANCE: f32 = 0.2;

impl Shown {
    fn eraser_tolerance(&self) -> Option<Slider> {
        self.eraser.as_ref().map(|e| e.0.tolerance.clone())
    }
}

/// Asks for a picture with Windows' file dialog, on a thread.
fn pick() {
    let Some(app) = editing(|e| e.app.id.clone()) else {
        return;
    };
    if let Some(path) = GIVEN.with(|g| g.borrow().clone()) {
        take(app, Given::File(path));
        return;
    }
    let Some(poster) = shown_ui().and_then(|u| u.poster().ok()) else {
        return;
    };
    let owner = Owner::clicked();
    let started = std::thread::Builder::new()
        .name("vanta-app-picture".into())
        .spawn(move || {
            let picked = file_dialog::over(owner, |d| {
                d.add_filter(file_dialog::kind(tr("Pictures")), &app_picture::PICTURES)
                    .add_filter(
                        file_dialog::kind(tr("Programs and shortcuts")),
                        &app_picture::ICONS,
                    )
                    .pick_file()
            });
            if let Some(path) = picked {
                poster.post(move || take(app, Given::File(path)));
            }
        });
    if let Err(e) = started {
        crate::log::error("app editor", &e);
    }
}

/// Reads the picture `given` on a thread and keeps it: then the app it was
/// chosen for (`app`, its id) wears it.
fn take(app: String, given: Given) {
    let (Some(data), Some(poster)) = (data(), shown_ui().and_then(|u| u.poster().ok())) else {
        return;
    };
    READING.with(|r| r.set(r.get() + 1));
    let started = std::thread::Builder::new()
        .name("vanta-app-picture".into())
        .spawn(move || {
            let _com = crate::desktop_icons::Com::new();
            let read = app_picture::read(&given).map(|picture| {
                let name = app_choice::keep_picture(&data, &picture);
                (picture, name)
            });
            poster.post(move || took(&app, read));
        });
    if let Err(e) = started {
        READING.with(|r| r.set(r.get().saturating_sub(1)));
        crate::log::error("app editor", &e);
    }
}

/// The picture given for `app` was read (none: it had none), and kept
/// under its name. Your image shows it, or says it had none; another
/// app's editor does not.
fn took(app: &str, read: Option<(Canvas, std::io::Result<String>)>) {
    READING.with(|r| r.set(r.get().saturating_sub(1)));
    if !editing(|e| e.app.id == app).unwrap_or(false) {
        return;
    }
    let read = match read {
        Some((picture, Ok(name))) => Some((picture, name)),
        Some((_, Err(e))) => {
            crate::log::error("app editor", &e);
            return;
        }
        None => None,
    };
    edit(|e| {
        if e.tab != Tab::Picture {
            e.tab = Tab::Picture;
            e.to_top = true;
        }
        let Some((picture, name)) = read else {
            e.unread = Some(Unread::File);
            return;
        };
        e.small = Some(Rc::new(picture.fitted(READ)));
        e.image = Some(Rc::new(picture));
        e.picture.source = Source::Picture(name);
        e.picture.cut = Cut::default();
        e.has_picture = true;
        e.unread = None;
    });
    keep();
    super::apps::rebuild();
}

/// The settings window `window` takes files dropped on it while the sheet
/// is open: the first of them is the picture. Once, as it is made.
pub(super) fn listen(window: &Window) {
    window.on_message(WM_DROPFILES, |w, _| {
        let drop = HDROP(w as *mut _);
        let files = app_picture::files(drop);
        // SAFETY: the drop Windows handed the window, let go once read.
        unsafe { DragFinish(drop) };
        // The first file; a folder only when nothing else came.
        let first = files.iter().find(|f| f.is_file()).or(files.first());
        let app = editing(|e| e.app.id.clone()).filter(|_| is_open());
        if let (Some(first), Some(app)) = (first, app) {
            take(app, Given::File(first.clone()));
        }
    });
}

/// A dropped file (winuser.h).
const WM_DROPFILES: u32 = 0x0233;

/// The window takes dropped files (`on`) or no longer.
fn accept_drops(window: Option<HWND>, on: bool) {
    let Some(hwnd) = window else {
        return;
    };
    // SAFETY: a window of this thread, or one already gone (then nothing).
    unsafe { DragAcceptFiles(hwnd, on) };
    HOST.with(|d| d.set(on.then_some(hwnd)));
}

/// A key no control took in the settings window: Ctrl+V or Shift+Insert
/// pastes a picture while the sheet is open.
pub(super) fn input(event: &Event) {
    let Event::Key(_, chord) = event else {
        return;
    };
    let keys = *chord == Chord::new(Mods::CTRL, Key(u16::from(b'V')))
        || *chord == Chord::new(Mods::SHIFT, Key::INSERT);
    if keys {
        paste();
    }
}

/// Takes the picture the clipboard holds, or says it holds none.
fn paste() {
    let Some(app) = editing(|e| e.app.id.clone()).filter(|_| is_open()) else {
        return;
    };
    let held = HELD.with(|h| h.borrow().clone());
    let given = match held {
        Some(held) => held,
        None => HOST.with(Cell::get).and_then(app_picture::pasted),
    };
    match given {
        Some(given) => take(app, given),
        None => {
            edit(|e| {
                if e.tab != Tab::Picture {
                    e.tab = Tab::Picture;
                    e.to_top = true;
                }
                e.unread = Some(Unread::Clipboard);
            });
            super::apps::rebuild();
        }
    }
}

/// What the picture's row says when none was found.
fn unread_text(unread: Unread) -> &'static str {
    match unread {
        Unread::File => tr("No picture in that file"),
        Unread::Clipboard => tr("No picture to paste"),
    }
}

/// The controls of a style: the plate, the symbol, the colours.
fn style_controls(b: &mut Builder, body: NodeId, part: Part) -> Result<Controls> {
    let cx = Rc::clone(b.cx());
    let styled = editing(|e| e.styled().clone()).unwrap_or_default();
    let st = styled.style;
    let heading = |b: &mut Builder, text: &str| {
        let l = Label::new(&cx, b.tree(), tr(text), Type::BODY_STRONG, TEXT_PRIMARY).heading();
        b.tree().append(body, l.node());
        b.still(l);
    };
    let slider = |b: &mut Builder, name: &str, min: f64, max: f64, value: f64, degrees: bool| {
        let s = Slider::new(
            &cx,
            b.tree(),
            tr(name),
            Range {
                min,
                max,
                value: value.round(),
                step: 1.0,
            },
        )?
        .width(b.tree(), SLIDER);
        let s = if degrees {
            s.format(super::apps_looks::degrees)
        } else {
            s.format(super::overview::percent)
        };
        b.live(s.clone());
        Ok::<_, windows::core::Error>(s)
    };
    let row = |b: &mut Builder, name: &str, node: NodeId| {
        SettingRow::new(&cx, b.tree(), None, tr(name), None, Trailing::Control(node))
    };

    // The plate.
    heading(b, "Plate");
    let shapes: Vec<String> = SHAPES.iter().map(|s| tr(s).to_owned()).collect();
    let shape = Select::new(
        &cx,
        &b.layer().clone(),
        b.tree(),
        tr("Shape"),
        &shapes,
        Some(shape_at(st.plate)),
    )?;
    shape.on_change(|i| {
        change(|s| {
            s.style.plate = match i {
                0 => Plate::None,
                1 => Plate::Squircle,
                2 => Plate::Rounded,
                3 => Plate::Circle,
                4 => Plate::Hex,
                _ => Plate::Radius(match s.style.plate {
                    Plate::Radius(r) => r,
                    _ => 0.2,
                }),
            };
        });
    });
    b.live(shape.clone());
    let corners = slider(
        b,
        "Corners",
        0.0,
        50.0,
        match st.plate {
            Plate::Radius(r) => f64::from(r * 100.0),
            _ => 20.0,
        },
        false,
    )?;
    corners.on_change(|v| {
        changing(|s| {
            if matches!(s.style.plate, Plate::Radius(_)) {
                s.style.plate = Plate::Radius(v as f32 / 100.0);
            }
        });
    });
    let fills: Vec<String> = FILLS.iter().map(|s| tr(s).to_owned()).collect();
    let fill = Select::new(
        &cx,
        &b.layer().clone(),
        b.tree(),
        tr("Fill"),
        &fills,
        Some(fill_at(st.fill)),
    )?;
    fill.on_change(|i| {
        change(|s| {
            let c = part_colour(&s.style, Part::Plate);
            s.style.fill = match i {
                0 => Fill::None,
                1 => Fill::Solid(c),
                2 => Fill::Gradient(c, darker(c)),
                3..=7 => Fill::Glass(Glass::ALL[i - 3]),
                _ => Fill::Auto,
            };
        });
    });
    b.live(fill.clone());
    let border = Toggle::new(&cx, b.tree(), "")?.on(st.border.is_some());
    border.on_change(|on| {
        change(|s| {
            s.style.border = on.then_some(Border {
                width: 0.02,
                colour: [0xFF, 0xFF, 0xFF, 0xFF],
            });
        });
    });
    let border_width = slider(
        b,
        "Border width",
        1.0,
        6.0,
        f64::from(st.border.map_or(2.0, |b| b.width * 100.0)),
        false,
    )?;
    border_width.on_change(|v| {
        changing(|s| {
            if let Some(b) = &mut s.style.border {
                b.width = v as f32 / 100.0;
            }
        });
    });
    let shadow = slider(
        b,
        "Inner shadow",
        0.0,
        100.0,
        f64::from(st.shadow * 100.0),
        false,
    )?;
    shadow.on_change(|v| changing(|s| s.style.shadow = v as f32 / 100.0));
    let plate_rows = vec![
        row(b, "Shape", shape.node())?,
        row(b, "Corners", corners.node())?,
        row(b, "Fill", fill.node())?,
        SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Border"),
            Some(tr("A line round the plate")),
            Trailing::Toggle(border.clone()),
        )?,
        row(b, "Border width", border_width.node())?,
        row(b, "Inner shadow", shadow.node())?,
    ];
    let group = SettingGroup::new(&cx, b.tree(), tr("Plate"), plate_rows)?;
    b.tree().append(body, group.node());
    b.live(group);

    // The symbol.
    heading(b, "Symbol");
    let size = slider(b, "Size", 40.0, 100.0, f64::from(st.scale * 100.0), false)?;
    size.on_change(|v| changing(|s| s.style.scale = v as f32 / 100.0));
    let across = slider(
        b,
        "Across",
        -25.0,
        25.0,
        f64::from(st.offset[0] * 100.0),
        false,
    )?;
    across.on_change(|v| changing(|s| s.style.offset[0] = v as f32 / 100.0));
    let down = slider(
        b,
        "Down",
        -25.0,
        25.0,
        f64::from(st.offset[1] * 100.0),
        false,
    )?;
    down.on_change(|v| changing(|s| s.style.offset[1] = v as f32 / 100.0));
    let turned = if st.rotation > 180.0 {
        st.rotation - 360.0
    } else {
        st.rotation
    };
    let turn = slider(b, "Turn", -180.0, 180.0, f64::from(turned), true)?;
    turn.on_change(|v| changing(|s| s.style.rotation = (v as f32).rem_euclid(360.0)));
    for slider in [
        &corners,
        &border_width,
        &shadow,
        &size,
        &across,
        &down,
        &turn,
    ] {
        slider.on_settle(|_| keep());
    }
    let names: Vec<String> = GLYPH_COLOURS.iter().map(|s| tr(s).to_owned()).collect();
    let colour = Select::new(
        &cx,
        &b.layer().clone(),
        b.tree(),
        tr("Symbol colour"),
        &names,
        Some(colour_at(st.colour)),
    )?;
    colour.on_change(|i| {
        change(|s| {
            let c = part_colour(&s.style, Part::Symbol);
            s.style.colour = match i {
                0 => GlyphColour::Original,
                1 => GlyphColour::Mono(c),
                _ => GlyphColour::Duotone(shade(c), c),
            };
        });
    });
    b.live(colour.clone());
    let matched = Toggle::new(&cx, b.tree(), "")?.on(styled.size.is_some());
    matched.on_change(|on| {
        let target = on.then(super::apps::listed_size).flatten();
        change(|s| s.size = target);
    });
    let size_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Size"),
        Some(tr(about_size(size_shows(&styled)))),
        Trailing::Control(size.node()),
    )?
    .wrap(b.tree());
    let symbol_rows = vec![
        size_row.clone(),
        row(b, "Across", across.node())?,
        row(b, "Down", down.node())?,
        row(b, "Turn", turn.node())?,
        row(b, "Symbol colour", colour.node())?,
        SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Same size as the apps beside it"),
            Some(tr("Looks as large as the other apps' icons")),
            Trailing::Toggle(matched.clone()),
        )?,
    ];
    let group = SettingGroup::new(&cx, b.tree(), tr("Symbol"), symbol_rows)?;
    b.tree().append(body, group.node());
    b.live(group);

    // The colours.
    heading(b, "Colours");
    let part_names: Vec<&str> = PARTS.iter().map(|(_, n)| tr(n)).collect();
    let at = PARTS.iter().position(|(p, _)| *p == part).unwrap_or(0);
    let parts = Segmented::new(&cx, b.tree(), tr("Colour of"), &part_names, at)?;
    b.tree().append(body, parts.node());
    parts.on_change(|i| {
        if let Some(&(p, _)) = PARTS.get(i) {
            edit(|e| e.part = p);
            let (colour, swatch) = editing(|e| {
                let st = &e.styled().style;
                (part_colour(st, p), swatch_of(st, p))
            })
            .unwrap_or((LIGHT_TILE, None));
            let shown = shown();
            if let Some(c) = shown.as_ref().and_then(|s| s.controls.as_ref()) {
                let _ = c.picker.set_colour(to_colour(colour));
                let _ = c.swatches.select(swatch);
            }
            enable();
        }
    });
    b.live(parts.clone());
    let quick = quick();
    let colours: Vec<(Color, &str)> = quick.iter().map(|(c, n)| (to_colour(*c), tr(n))).collect();
    let now = part_colour(&st, part);
    let swatches = ColorSwatchRow::new(
        &cx,
        b.tree(),
        tr("Quick colours"),
        &colours,
        swatch_of(&st, part),
    )?;
    b.tree().append(body, swatches.node());
    let picker = ColorPicker::new(
        &cx,
        b.tree(),
        &PickerWords {
            name: tr("Colour picker"),
            square: tr("Saturation and brightness"),
            hue: tr("Hue"),
            hex: tr("Hex value"),
            hex_hint: tr("#RRGGBB"),
            eyedropper: tr("Pick a colour from the screen"),
            not_a_colour: tr("Write the colour as six hex digits, for example #7C6CFF."),
        },
        to_colour(now),
    )?
    .square_value(|s, v| {
        trf(
            "Saturation {} %, brightness {} %",
            &[&(s * 100.0).round(), &(v * 100.0).round()],
        )
    })
    .hue_value(|h| trf("{} degrees", &[&h.round()]));
    b.tree().append(body, picker.node());
    let q = quick.clone();
    swatches.on_change(move |i| {
        let Some(&(c, _)) = q.get(i) else {
            return;
        };
        if let Some(p) = shown().and_then(|s| s.controls.as_ref().map(|c| c.picker.clone())) {
            let _ = p.set_colour(to_colour(c));
        }
        let part = editing(|e| e.part).unwrap_or_default();
        change(|s| set_part(&mut s.style, part, c));
    });
    picker.on_change(move |c| {
        let c = from_colour(c);
        let part = editing(|e| e.part).unwrap_or_default();
        changing(|s| set_part(&mut s.style, part, c));
        if let Some(row) = shown().and_then(|s| s.controls.as_ref().map(|c| c.swatches.clone())) {
            let _ = row.select(quick.iter().position(|(q, _)| *q == c));
        }
    });
    picker.on_settle(|_| keep());
    b.live(swatches.clone());
    b.live(picker.clone());
    Ok(Controls {
        shape,
        corners,
        fill,
        border,
        border_width,
        shadow,
        size,
        size_row,
        across,
        down,
        turn,
        colour,
        matched,
        part: parts,
        swatches,
        picker,
    })
}

/// The picture erased by hand: dragging over it clears a round brush.
#[derive(Clone)]
struct Eraser(Rc<EraserInner>);

struct EraserInner {
    picture: Picture,
    name: String,
    /// Where it is in the window, DIPs.
    frame: Cell<Rect>,
    /// Where the drag started, as a part of the side.
    from: Cell<(f32, f32)>,
    /// "Start again", woken by a dab.
    again: Button,
    tolerance: Slider,
    scale: f32,
}

impl Eraser {
    fn new(
        cx: &Rc<vanta_ui::widgets::Context>,
        tree: &mut Tree,
        name: &str,
        again: Button,
        tolerance: Slider,
    ) -> Self {
        let picture = Picture::new(cx, tree, ERASER);
        tree.set_props(picture.node(), Props::aligned(Align::Center, Align::Start));
        Self(Rc::new(EraserInner {
            picture,
            name: name.to_owned(),
            frame: Cell::new(Rect::default()),
            from: Cell::new((0.0, 0.0)),
            again,
            tolerance,
            scale: cx.scale,
        }))
    }

    /// The picture as it is cut, on a checkerboard.
    fn redraw(&self) {
        let px = (ERASER * self.0.scale).round() as u32;
        let made = editing(|e| {
            let small = e.small.as_ref()?;
            let cut = app_choice::cut(small, &e.picture.cut).fitted(px);
            let mut out = edit::checkerboard(px, (8.0 * self.0.scale).round().max(1.0) as u32);
            out.place(&cut, 0, 0);
            out.round_corners(radius::SM * self.0.scale);
            Some(Rc::new(Pixels {
                width: out.width,
                height: out.height,
                bgra: out.to_bgra8_premultiplied(),
            }))
        })
        .flatten();
        let _ = self.0.picture.set_pixels(made);
    }

    /// A dab where the pointer is (DIPs, in the window).
    fn dab(&self, at: (f32, f32)) -> (f32, f32) {
        let f = self.0.frame.get();
        let side = f.w.max(1.0);
        ((at.0 - f.x) / side, (at.1 - f.y) / side)
    }

    fn erase(&self, at: (f32, f32)) {
        let Some(r) = editing(|e| e.brush) else {
            return;
        };
        edit(|e| {
            e.picture.cut.dabs.push(Dab {
                x: at.0,
                y: at.1,
                r,
            })
        });
        let _ = self.0.again.set_enabled(true);
        self.redraw();
        if let Some(s) = shown() {
            let _ = s.preview.set_pixels(preview_now(s.scale, s.rtl));
        }
    }
}

impl Widget for Eraser {
    fn node(&self) -> NodeId {
        self.0.picture.node()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        self.0.frame.set(tree.absolute(self.node()));
        self.0.picture.show(tree, scene)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.frame.set(tree.absolute(self.node()));
        self.0.picture.place(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        map.insert(
            self.node(),
            Interactive {
                focusable: false,
                draggable: true,
                cursor: Cursor::Hand,
                ring: false,
                ..Interactive::default()
            },
        );
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = self.node();
        match *event {
            Event::Down(n, at, _) if n == me => {
                let p = self.dab(at);
                self.0.from.set(p);
                self.erase(p);
                Ok(true)
            }
            Event::Drag(n, (dx, dy)) if n == me => {
                let side = self.0.frame.get().w.max(1.0);
                let (x, y) = self.0.from.get();
                self.erase((x + dx / side, y + dy / side));
                Ok(true)
            }
            Event::DragEnd(n, _) | Event::Press(n, false) if n == me => {
                keep();
                Ok(true)
            }
            Event::DragStart(n) if n == me => Ok(true),
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        out.push(Access::new(self.node(), Role::Group, self.0.name.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_symbol_made_as_large_as_its_neighbours_has_no_size_of_its_own() {
        let mut s = Styled::default();
        assert_eq!(s.style.plate, Plate::None);
        assert!(size_shows(&s), "nothing else sizes it");
        s.size = Some(0.6);
        assert!(!size_shows(&s));
        // A shape alone draws nothing; its fill or its border does.
        s.style.plate = Plate::Circle;
        assert!(!size_shows(&s));
        s.style.fill = Fill::Solid([1, 2, 3]);
        assert!(size_shows(&s));
        s.style.fill = Fill::None;
        s.style.border = Some(Border {
            width: 0.02,
            colour: [255, 255, 255, 255],
        });
        assert!(size_shows(&s));
    }
}
