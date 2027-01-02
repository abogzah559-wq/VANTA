//! Widgets (`02` §7): the controls every VANTA surface is built from.
//!
//! A widget is a node (or a few) of the app's layout tree. The app keeps
//! its widgets in the tree's order and, through [`Widget`]:
//!
//! - after the first layout, shows each (`show`): it makes its visuals in
//!   the scene; after a later layout, places each (`place`);
//! - gives the window the nodes that take input (`interactive`), and hands
//!   each widget the window's input (`input`) until one takes it;
//! - reads what each is to assistive technology (`access`), what F1.10's
//!   UI Automation providers give to Narrator.
//!
//! States (`02` §5): hovered, a border of `line.strong` and a 3 % lift
//! (white in dark, black in light) fade in with `m.snap`; a filled plate
//! (the accent, danger) and a flat one (a segment, a tab) take the lift
//! alone, a filled one away from its text ([`crate::tokens::lift_on`]);
//! pressed, the element shrinks to 0.97 with `m.snap` and shows hovered;
//! focused from the keyboard, the window's focus ring; disabled, no accent
//! and no input: a neutral control keeps its edge alone, a filled one is
//! `line.subtle`, text and glyphs `text.tertiary`. A state can be pinned
//! ([`Widget::pin`]) to show it without the user: the Gallery's rows of
//! states and its pictures.
//!
//! Right to left, each widget lays its parts out mirrored, and the arrow
//! keys that move along a row follow the way they point.
//!
//! The batches: [`button`] (Button, IconButton), [`choice`] (Toggle,
//! Checkbox, Radio), [`pick`] (Segmented, Tabs), [`range`] (Slider,
//! RangeSlider, Stepper), [`status`] (Badge, Chip, KeyCap, Banner),
//! [`progress`] (ProgressBar, ProgressRing, Spinner, Skeleton), [`tip`]
//! (Tooltip), [`frame`] (Card, SettingRow, SettingGroup, Disclosure,
//! EmptyState); then [`scroll`] (ScrollView), [`field`] (TextField,
//! SearchField), [`layer`] (what opens over the window), [`menu`] (Menu,
//! a context menu too), [`select`] (Select, ComboBox), [`dialog`] (Popover,
//! Dialog, Sheet), [`toast`] (Toaster), [`list`] (VirtualList and its grid),
//! [`colour`] (ColorSwatchRow, ColorPicker, ColorButton), [`order`]
//! (OrderGroup), [`hotkey`] (HotkeyField),
//! [`stage`] (PreviewStage), [`chart`] (Sparkline, LineChart, BarMeter,
//! Gauge), [`level`] (LevelMeter), [`curve`] (CurveEditor), [`sidebar`] (Sidebar), [`titlebar`] (TitleBar), [`wizard`]
//! (the stepper wizard).
//!
//! `#![allow(unsafe_code)]`: Direct2D drawing calls.
#![allow(unsafe_code)]

pub mod button;
pub mod chart;
pub mod choice;
pub mod colour;
pub mod curve;
pub mod dialog;
pub mod field;
pub mod focal;
pub mod frame;
pub mod hotkey;
pub mod label;
pub mod layer;
pub mod level;
pub mod list;
pub mod menu;
pub mod order;
pub mod palette;
pub mod pick;
pub mod picture;
pub mod progress;
pub mod range;
pub mod region;
pub mod scroll;
pub mod select;
pub mod sidebar;
pub mod slide;
pub mod stage;
pub mod status;
pub mod tip;
pub mod titlebar;
pub mod toast;
pub mod wizard;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use windows::core::{Interface, Result};
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Geometry, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_ROUNDED_RECT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::UI::Composition::{
    CompositionBrush, CompositionDropShadowSourcePolicy, CompositionRoundedRectangleGeometry,
    CompositionSpriteShape, CompositionStretch, ContainerVisual, ShapeVisual, SpriteVisual, Visual,
};
use windows_numerics::{Matrix3x2, Vector2, Vector3};

pub use crate::access::TextView;
use crate::glass::{self, Backdrop, Kind, Material};
use crate::icon::{draw, Icon};
use crate::input::{Event, Interactive};
use crate::layout::{Direction, NodeId, Rect, Tree};
use crate::motion::{Animated, Motion, Spring, SNAP};
use crate::scene::Scene;
use crate::surface::{d2d, ui_color, Paint, Surface};
use crate::text::{draw_width, label_para, Para, Style, Text};
use crate::tokens::motion::PRESS_SCALE;
use crate::tokens::shadow::CONTACT;
use crate::tokens::{
    accent_seen, focus, over_theme, Color, Theme, Token, FILL_SUBTLE, HOVER_LIFT, LINE_STRONG,
    LINE_SUBTLE, TEXT_TERTIARY,
};
use crate::ui::{tell, Ui};
use crate::window::Window;

/// What every widget does (see the module).
pub trait Widget {
    /// The node layout places it at.
    fn node(&self) -> NodeId;
    /// Makes what it shows, once the tree is laid out: its node's visual
    /// goes into `scene`. Show a widget after the widgets around it.
    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()>;
    /// Takes its frame from a new layout.
    fn place(&self, tree: &Tree) -> Result<()>;
    /// Its nodes that take input, and how.
    fn interactive(&self, _map: &mut HashMap<NodeId, Interactive>) {}
    /// An input event: whether it was for one of its nodes.
    fn input(&self, _window: &Window, _event: &Event) -> Result<bool> {
        Ok(false)
    }
    /// What its nodes are to assistive technology.
    fn access(&self, _out: &mut Vec<Access>) {}
    /// It takes keys for what it holds, after the focused control had them
    /// (a scroll view's arrows and Home/End, as a Windows page's scroll
    /// takes only the keys its focused control does not use).
    fn keys_last(&self) -> bool {
        false
    }
    /// Shows a state without the user (none: as the user left it).
    fn pin(&self, _pin: Option<Pin>) -> Result<()> {
        Ok(())
    }
}

thread_local! {
    static HOOKS: Cell<bool> = const { Cell::new(true) };
}

/// Lets this thread's widgets install low-level hooks (by default) or not.
/// A test turns them off: the eyedropper and a recording hotkey field then
/// hear only their window and what the test gives them, so a test never
/// takes the keys or clicks of whoever is using the computer.
pub fn allow_hooks(on: bool) {
    HOOKS.with(|h| h.set(on));
}

fn hooks_allowed() -> bool {
    HOOKS.with(Cell::get)
}

type Callback<T> = Rc<dyn Fn(T)>;

/// The app's function a widget calls when the user changes it.
pub struct Handler<T>(RefCell<Option<Callback<T>>>);

impl<T> Default for Handler<T> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<T> Handler<T> {
    pub fn set(&self, f: impl Fn(T) + 'static) {
        *self.0.borrow_mut() = Some(Rc::new(f));
    }

    /// Whether somebody is to be told.
    pub fn is_set(&self) -> bool {
        self.0.borrow().is_some()
    }

    /// Calls it, holding no borrow while it runs.
    pub fn call(&self, value: T) {
        let f = self.0.borrow().clone();
        if let Some(f) = f {
            f(value);
        }
    }
}

/// A state shown without the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    Hover,
    Press,
    /// With the focus ring, as after Tab.
    Focus,
}

/// What an element is to assistive technology (`01` §3: name, role and
/// state; F1.10 gives them to UI Automation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Button,
    /// A button that stays down while it is on (a chip).
    ToggleButton,
    Switch,
    CheckBox,
    RadioButton,
    /// The radio buttons, segments or tabs it holds.
    RadioGroup,
    TabList,
    Tab,
    Slider,
    SpinButton,
    ProgressBar,
    Text,
    /// A page's title: a text marked heading, level 1 (WAI-ARIA `heading`;
    /// UI Automation's heading level), as Windows 11's Settings marks its
    /// pages' titles.
    Heading,
    ToolTip,
    /// A card or a group of rows.
    Group,
    /// A message that needs attention now (a warning or a danger banner;
    /// WAI-ARIA `alert`, read out at once).
    Alert,
    /// A message that can wait its turn (an info or ok banner; WAI-ARIA
    /// `status`, read out when the reader is free).
    Status,
    /// A region that scrolls (UI Automation's pane with the scroll
    /// pattern): its range is how far down it is.
    Pane,
    /// A field of text (WAI-ARIA `textbox`, UI Automation's edit): its
    /// value is the text.
    Edit,
    /// A menu over the window, and an item of it (a check item has its
    /// state, a submenu's item whether it is open).
    Menu,
    MenuItem,
    /// A select's list over the window, and an option of it (selected or
    /// not).
    List,
    ListItem,
    /// A select or a combo box: its value is what it shows, expanded while
    /// its list is open.
    ComboBox,
    /// A dialog or a sheet over the window (WAI-ARIA `dialog`, modal).
    Dialog,
    /// A window's title bar (UI Automation's), named by its title.
    TitleBar,
}

/// A check box's, a switch's or a toggle button's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    Off,
    On,
    /// Some of what it stands for is on (a check box over others).
    Mixed,
}

/// A slider's, a stepper's or a progress bar's numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub min: f64,
    pub max: f64,
    pub value: f64,
    /// What one arrow key moves it by.
    pub step: f64,
}

#[derive(Clone)]
pub struct Access {
    pub node: NodeId,
    pub role: Role,
    pub name: String,
    /// More about it: a row's caption, a button's tooltip.
    pub description: String,
    pub enabled: bool,
    pub checked: Option<Checked>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub range: Option<Range>,
    /// Its value as read out ("40 %").
    pub value: Option<String>,
    /// What Page Up and Page Down move its range by (none: a step).
    pub page: Option<f64>,
    /// A field's text, read by character, word and line ([`TextView`]).
    pub text: Option<Rc<dyn TextView>>,
}

impl PartialEq for Access {
    /// The same element in the same state: a field's text and selection
    /// as they are now.
    fn eq(&self, other: &Self) -> bool {
        let text = |a: &Self| a.text.as_ref().map(|t| (t.text(), t.selection()));
        self.node == other.node
            && self.role == other.role
            && self.name == other.name
            && self.description == other.description
            && self.enabled == other.enabled
            && self.checked == other.checked
            && self.selected == other.selected
            && self.expanded == other.expanded
            && self.range == other.range
            && self.value == other.value
            && self.page == other.page
            && text(self) == text(other)
    }
}

impl fmt::Debug for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Access")
            .field("node", &self.node)
            .field("role", &self.role)
            .field("name", &self.name)
            .field("description", &self.description)
            .field("enabled", &self.enabled)
            .field("checked", &self.checked)
            .field("selected", &self.selected)
            .field("expanded", &self.expanded)
            .field("range", &self.range)
            .field("value", &self.value)
            .field("page", &self.page)
            .field(
                "text",
                &self.text.as_ref().map(|t| (t.text(), t.selection())),
            )
            .finish()
    }
}

impl Access {
    pub fn new(node: NodeId, role: Role, name: impl Into<String>) -> Self {
        Self {
            node,
            role,
            name: name.into(),
            description: String::new(),
            enabled: true,
            checked: None,
            selected: None,
            expanded: None,
            range: None,
            value: None,
            page: None,
            text: None,
        }
    }
}

/// How a plate looks: its corners' radii (top left, top right, bottom
/// right, bottom left), its fill and its one-pixel edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub corners: [f32; 4],
    pub fill: Color,
    pub line: Option<Color>,
    /// Hovered, its edge turns `line.strong` (`02` §5). Off for the rows of
    /// a group, which only lighten.
    pub edge: bool,
}

impl Look {
    pub const fn new(corner: f32, fill: Color, line: Option<Color>) -> Self {
        Self {
            corners: [corner; 4],
            fill,
            line,
            edge: true,
        }
    }

    /// Hovered, it only lightens.
    pub const fn flat(self) -> Self {
        Self {
            edge: false,
            ..self
        }
    }

    /// With these corners (top left, top right, bottom right, bottom left).
    pub const fn corners(self, corners: [f32; 4]) -> Self {
        Self { corners, ..self }
    }

    fn corner(&self) -> f32 {
        self.corners.iter().copied().fold(0.0, f32::max)
    }
}

/// Nothing: a plate that is not there.
pub const CLEAR: Color = Color {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.0,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Plate {
        corners: [u32; 4],
        fill: [u32; 4],
        line: Option<[u32; 4]>,
        edge: bool,
        hover: bool,
    },
    Icon {
        icon: Icon,
        colour: [u32; 4],
        size: u32,
        rtl: bool,
    },
}

fn bits(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

/// A brush its widgets share, and the surface it shows.
struct Shared {
    _surface: Surface,
    brush: CompositionBrush,
}

/// A change a widget asks for: of the app's layout tree, or of its tree
/// and scene (parts it made after it was shown: a virtual list's new
/// rows).
pub struct Job {
    kind: JobKind,
    /// The part whose widget asked went meanwhile ([`Context::part`]).
    gone: Rc<Cell<bool>>,
}

type TreeJob = Box<dyn FnOnce(&mut Tree)>;
type SceneJob = Box<dyn FnOnce(&mut Tree, &mut Scene) -> Result<()>>;

enum JobKind {
    Tree(TreeJob),
    Scene(SceneJob),
}

impl Job {
    /// Runs it on the app's tree and scene; not when the part that asked
    /// went meanwhile (the nodes it names are gone).
    pub fn run(self, tree: &mut Tree, scene: &mut Scene) -> Result<()> {
        if self.gone.get() {
            return Ok(());
        }
        match self.kind {
            JobKind::Tree(f) => {
                f(tree);
                Ok(())
            }
            JobKind::Scene(f) => f(tree, scene),
        }
    }
}

/// What widgets are made with: the UI thread, the fonts, the theme, the
/// direction, the scale and the accent. It keeps the plates and icons its
/// widgets share: each look is drawn once.
///
/// A widget that changes the tree (a scroll view scrolling, a popup
/// opening) asks for it ([`Context::change_tree`]); soon after, out of the
/// input's way, the app runs what was asked on its tree, lays it out,
/// places the widgets, gives the window a new map, then runs what waited
/// for that ([`Context::when_laid_out`]).
pub struct Context {
    pub ui: Rc<Ui>,
    pub text: Rc<Text>,
    pub theme: Theme,
    pub direction: Direction,
    /// Which way its words read ([`Context::set_reading`]).
    reading: Cell<Direction>,
    /// Physical pixels a DIP.
    pub scale: f32,
    pub accent: Color,
    /// A theme lies behind the widgets (`04` S6): each control sits on a
    /// Smoked micro-plate.
    pub themed: bool,
    shared: Rc<RefCell<HashMap<Key, Rc<Shared>>>>,
    remap: RefCell<Option<Rc<dyn Fn()>>>,
    jobs: RefCell<Vec<Job>>,
    laid_out: RefCell<Vec<Box<dyn FnOnce()>>>,
    on_tree: RefCell<Option<Rc<dyn Fn()>>>,
    /// The view's context, for a part of the view drawn in another theme
    /// ([`Context::within`]) or one that comes and goes on its own
    /// ([`Context::part`]): its changes, maps and layouts are the view's.
    parent: Option<Rc<Context>>,
    /// Its part went ([`Context::let_go`]).
    gone: Rc<Cell<bool>>,
}

impl Context {
    pub fn new(ui: &Rc<Ui>, theme: Theme, direction: Direction, scale: f32) -> Result<Rc<Self>> {
        Self::over(ui, theme, direction, scale, None)
    }

    /// As [`Context::new`], over a theme whose accent is `themed` (none:
    /// no theme, the UI's accent, [`Ui::accent`]): the widgets take its
    /// accent, the controls their micro-plates (`04` S6).
    pub fn over(
        ui: &Rc<Ui>,
        theme: Theme,
        direction: Direction,
        scale: f32,
        themed: Option<Color>,
    ) -> Result<Rc<Self>> {
        let accent = themed.unwrap_or_else(|| accent_seen(ui.accent(), theme));
        Self::make(ui, theme, direction, scale, accent, themed.is_some())
    }

    /// For a part of `parent`'s view drawn in `theme`, over a theme whose
    /// accent is `themed` (none: no theme): the widgets made with it take
    /// those colours and micro-plates, and what they ask of the tree, the
    /// window's map and the layout goes to `parent`'s view. A header laid
    /// on a theme in a panel that is not (`04` S6: the widgets panel's).
    pub fn within(parent: &Rc<Context>, theme: Theme, themed: Option<Color>) -> Result<Rc<Self>> {
        let accent = themed.unwrap_or(parent.accent);
        let mut cx = Self::make(
            &parent.ui,
            theme,
            parent.direction,
            parent.scale,
            accent,
            themed.is_some(),
        )?;
        if let Some(me) = Rc::get_mut(&mut cx) {
            me.parent = Some(Rc::clone(parent));
            me.gone = Rc::clone(&parent.gone);
            me.reading = parent.reading.clone();
        }
        Ok(cx)
    }

    /// For a part of `parent`'s view that comes and goes on its own (a page
    /// of a window of many): drawn as the view is, sharing its plates and
    /// icons, and what its widgets ask goes to the view, until the part
    /// goes ([`Context::let_go`]).
    pub fn part(parent: &Rc<Context>) -> Rc<Self> {
        Rc::new(Self {
            ui: Rc::clone(&parent.ui),
            text: Rc::clone(&parent.text),
            theme: parent.theme,
            direction: parent.direction,
            reading: parent.reading.clone(),
            scale: parent.scale,
            accent: parent.accent,
            themed: parent.themed,
            shared: Rc::clone(&parent.shared),
            remap: RefCell::default(),
            jobs: RefCell::default(),
            laid_out: RefCell::default(),
            on_tree: RefCell::default(),
            parent: Some(Rc::clone(parent)),
            gone: Rc::default(),
        })
    }

    /// Its part goes: what its widgets asked and did not get yet, and what
    /// they ask from now on (one held by a thread's answer, a timer), is
    /// dropped, as it names nodes that are gone.
    pub fn let_go(&self) {
        self.gone.set(true);
    }

    /// The context of the view it is in: its own when it is no part's.
    pub fn view(self: &Rc<Self>) -> Rc<Self> {
        let mut at = self;
        while let Some(parent) = &at.parent {
            at = parent;
        }
        Rc::clone(at)
    }

    /// As [`Context::new`], its accent `accent` whatever the UI's: a
    /// preview of a look with an accent of its own (`04` S7, a kit's).
    pub fn tinted(
        ui: &Rc<Ui>,
        theme: Theme,
        direction: Direction,
        scale: f32,
        accent: Color,
    ) -> Result<Rc<Self>> {
        Self::make(ui, theme, direction, scale, accent, false)
    }

    fn make(
        ui: &Rc<Ui>,
        theme: Theme,
        direction: Direction,
        scale: f32,
        accent: Color,
        themed: bool,
    ) -> Result<Rc<Self>> {
        Ok(Rc::new(Self {
            ui: Rc::clone(ui),
            text: ui.text()?,
            theme,
            direction,
            reading: Cell::new(direction),
            scale,
            accent,
            themed,
            shared: Rc::default(),
            remap: RefCell::default(),
            jobs: RefCell::default(),
            laid_out: RefCell::default(),
            on_tree: RefCell::default(),
            parent: None,
            gone: Rc::default(),
        }))
    }

    /// Runs `f` soon after a widget asked to change the tree: the app takes
    /// the changes ([`Context::take_jobs`]), runs them on its tree, lays it
    /// out, places its widgets, maps the window, then calls
    /// [`Context::laid_out`].
    pub fn on_tree(&self, f: impl Fn() + 'static) {
        *self.on_tree.borrow_mut() = Some(Rc::new(f));
    }

    /// Asks the app to run `job` on its tree (see [`Context::on_tree`]).
    pub fn change_tree(self: &Rc<Self>, job: impl FnOnce(&mut Tree) + 'static) {
        self.ask(Job {
            kind: JobKind::Tree(Box::new(job)),
            gone: Rc::clone(&self.gone),
        });
    }

    /// Asks the app to run `job` on its tree and scene, in turn with the
    /// tree's changes: a widget shows the parts it made after it was shown
    /// ([`Scene::show`] before they are laid out; their `place` follows).
    pub fn change_scene(
        self: &Rc<Self>,
        job: impl FnOnce(&mut Tree, &mut Scene) -> Result<()> + 'static,
    ) {
        self.ask(Job {
            kind: JobKind::Scene(Box::new(job)),
            gone: Rc::clone(&self.gone),
        });
    }

    /// Whether changes are waiting for the app. An app that runs them
    /// again while some wait, before it gives the thread back, shows a
    /// widget's second step (rows made where a scroll went) in the same
    /// frame as its first.
    pub fn waiting(&self) -> bool {
        if let Some(parent) = &self.parent {
            return parent.waiting();
        }
        !self.jobs.borrow().is_empty()
    }

    fn ask(self: &Rc<Self>, job: Job) {
        if self.gone.get() {
            return;
        }
        if let Some(parent) = &self.parent {
            parent.ask(job);
            return;
        }
        let first = {
            let mut jobs = self.jobs.borrow_mut();
            jobs.push(job);
            jobs.len() == 1
        };
        if first {
            let me = Rc::downgrade(self);
            let asked = self.ui.after(std::time::Duration::ZERO, move || {
                if let Some(me) = me.upgrade() {
                    let f = me.on_tree.borrow().clone();
                    match f {
                        Some(f) => f(),
                        None => {
                            me.jobs.borrow_mut().clear();
                        }
                    }
                }
            });
            tell(asked);
        }
    }

    /// The changes asked for since the last call.
    pub fn take_jobs(&self) -> Vec<Job> {
        std::mem::take(&mut *self.jobs.borrow_mut())
    }

    /// Runs `f` once the app has laid out the changes asked for so far
    /// (at once when none is waiting).
    pub fn when_laid_out(&self, f: impl FnOnce() + 'static) {
        self.wait_laid_out(Box::new(f));
    }

    fn wait_laid_out(&self, f: Box<dyn FnOnce()>) {
        if self.gone.get() {
            return;
        }
        if let Some(parent) = &self.parent {
            let gone = Rc::clone(&self.gone);
            parent.wait_laid_out(Box::new(move || {
                if !gone.get() {
                    f();
                }
            }));
            return;
        }
        if self.jobs.borrow().is_empty() {
            f();
        } else {
            self.laid_out.borrow_mut().push(f);
        }
    }

    /// The app has laid out the changes: what waited for it runs.
    pub fn laid_out(&self) {
        let waiting = std::mem::take(&mut *self.laid_out.borrow_mut());
        for f in waiting {
            f();
        }
    }

    /// Runs `f` when what a widget takes from input changed (a group's tab
    /// stop moved, a widget was enabled or disabled): the app gives the
    /// window a new map.
    pub fn on_remap(&self, f: impl Fn() + 'static) {
        *self.remap.borrow_mut() = Some(Rc::new(f));
    }

    /// A widget's input changed (see [`Context::on_remap`]).
    pub fn remap(&self) {
        if let Some(parent) = &self.parent {
            parent.remap();
            return;
        }
        let f = self.remap.borrow().clone();
        if let Some(f) = f {
            f();
        }
    }

    pub fn rtl(&self) -> bool {
        self.direction == Direction::Rtl
    }

    pub fn para(&self) -> Para {
        Para::new(self.reading.get())
    }

    /// The words read `reading`, whatever the way the widgets stand: the
    /// bar stands as Windows' taskbar does, its words are in the app's
    /// language. As the widgets stand until it is said.
    pub fn set_reading(&self, reading: Direction) {
        self.reading.set(reading);
    }

    /// Which way the words read ([`Context::set_reading`]).
    pub fn reading(&self) -> Direction {
        self.reading.get()
    }

    pub fn motion(&self) -> &Rc<Motion> {
        self.ui.motion()
    }

    pub fn colour(&self, token: Token) -> Color {
        token.get(self.theme)
    }

    /// `c` as it is drawn here: over a theme's picture, light enough for
    /// it ([`over_theme`]).
    pub fn seen(&self, c: Color) -> Color {
        if self.themed {
            over_theme(c)
        } else {
            c
        }
    }

    /// `x` from the start edge of a box `width` wide, as drawn: from the
    /// left, or from the right right to left.
    pub fn x(&self, x: f32, w: f32, width: f32) -> f32 {
        if self.rtl() {
            width - x - w
        } else {
            x
        }
    }

    /// `v` DIPs on the nearest physical pixel.
    pub fn snap(&self, v: f32) -> f32 {
        (v * self.scale).round() / self.scale
    }

    /// The width of `text` in `style` on one line, whole DIPs.
    pub fn measure(&self, text: &str, style: Style) -> f32 {
        self.text
            .measure(text, style, self.para().single_line(), f32::INFINITY)
            .map_or(0.0, |s| s.w.ceil())
    }

    /// A brush drawing `look` at any size, hovered (3 % more white and
    /// `line.strong`, `02` §5) or not: drawn once, its corners kept and its
    /// middle stretched.
    pub fn plate(&self, look: Look, hover: bool) -> Result<CompositionBrush> {
        let key = Key::Plate {
            corners: look.corners.map(f32::to_bits),
            fill: bits(look.fill),
            line: look.line.map(bits),
            edge: look.edge,
            hover,
        };
        if let Some(s) = self.shared.borrow().get(&key) {
            return Ok(s.brush.clone());
        }
        // The corners in the surface's pixels (shown at their size in
        // DIPs), whole pixels, and the plate drawn over the whole surface:
        // its far edges land on a pixel as its near ones do (drawn 52.5
        // pixels wide into 53, its right and bottom edges spread over two
        // pixels at half strength). A square plate (a nested well) keeps
        // its edge a pixel wide round a centre of whole pixels: stretched,
        // that centre is its fill alone.
        let corner = look.corner();
        let inset = if corner > 0.0 {
            (corner * self.scale).ceil()
        } else {
            1.0
        };
        let side = (2.0 * inset + (2.0 * self.scale).ceil()) / self.scale;
        let strong = self.colour(LINE_STRONG);
        // A filled plate (flat, opaque: the accent, danger) lifts away from
        // the text on it; any other takes the theme's lift.
        let lift = if !look.edge && look.fill.a > 0.99 {
            crate::tokens::lift_on(look.fill)
        } else {
            self.colour(HOVER_LIFT)
        };
        let surface = self.ui.surfaces().create(
            WinSize {
                Width: side,
                Height: side,
            },
            self.scale,
            Box::new(move |dc, size| {
                let r = full(size);
                if hover {
                    // An edge stronger than `line.strong` (a check box's)
                    // stays as it is.
                    let edge = match look.line {
                        _ if !look.edge => None,
                        Some(l) if l.a > 0.5 => Some(l),
                        _ => Some(strong),
                    };
                    plate(dc, r, look.corners, look.fill, None)?;
                    plate(dc, r, look.corners, lift, edge)
                } else {
                    plate(dc, r, look.corners, look.fill, look.line)
                }
            }),
        )?;
        // Stretched to the sprite's shape, not kept square.
        surface.brush().SetStretch(CompositionStretch::Fill)?;
        let nine = self.ui.compositor().CreateNineGridBrush()?;
        nine.SetSource(surface.brush())?;
        nine.SetInsets(inset)?;
        nine.SetInsetScales(1.0 / self.scale)?;
        let brush: CompositionBrush = nine.cast()?;
        self.shared.borrow_mut().insert(
            key,
            Rc::new(Shared {
                _surface: surface,
                brush: brush.clone(),
            }),
        );
        Ok(brush)
    }

    /// A brush drawing `icon` in `colour` in a box `size` DIPs square,
    /// mirrored right to left when it points a way.
    pub fn icon(&self, icon: Icon, colour: Color, size: f32) -> Result<CompositionBrush> {
        let rtl = self.rtl() && icon.mirrored();
        let key = Key::Icon {
            icon,
            colour: bits(colour),
            size: size.to_bits(),
            rtl,
        };
        if let Some(s) = self.shared.borrow().get(&key) {
            return Ok(s.brush.clone());
        }
        let direction = self.direction;
        let surface = self.ui.surfaces().create(
            WinSize {
                Width: size,
                Height: size,
            },
            self.scale,
            Box::new(move |dc, s| draw(dc, icon, (0.0, 0.0), s.Width, colour, direction)),
        )?;
        let brush: CompositionBrush = surface.brush().cast()?;
        self.shared.borrow_mut().insert(
            key,
            Rc::new(Shared {
                _surface: surface,
                brush: brush.clone(),
            }),
        );
        Ok(brush)
    }

    /// A sprite showing `brush`, filling its parent.
    pub fn layer(
        &self,
        parent: &ContainerVisual,
        brush: &CompositionBrush,
    ) -> Result<SpriteVisual> {
        let sprite = self.ui.compositor().CreateSpriteVisual()?;
        sprite.SetBrush(brush)?;
        sprite.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
        parent.Children()?.InsertAtTop(&sprite)?;
        Ok(sprite)
    }

    /// A sprite showing `brush` at `size`, placed by its owner.
    pub fn sprite(
        &self,
        parent: &ContainerVisual,
        brush: &CompositionBrush,
        size: (f32, f32),
    ) -> Result<SpriteVisual> {
        let sprite = self.ui.compositor().CreateSpriteVisual()?;
        sprite.SetBrush(brush)?;
        sprite.SetSize(v2(size.0, size.1))?;
        parent.Children()?.InsertAtTop(&sprite)?;
        Ok(sprite)
    }

    /// A container in `parent`, filling it.
    pub fn container(&self, parent: &ContainerVisual) -> Result<ContainerVisual> {
        let c = self.ui.compositor().CreateContainerVisual()?;
        c.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
        parent.Children()?.InsertAtTop(&c)?;
        Ok(c)
    }
}

/// An element's plate: its look at rest, and its hover look over it,
/// faded in and out with `m.snap`. A plate of [`CLEAR`] shows only when
/// hovered (a ghost button).
pub struct Plate {
    holder: ContainerVisual,
    rest: SpriteVisual,
    hover: SpriteVisual,
    fade: Animated,
    look: Cell<Option<Look>>,
}

impl Plate {
    /// A plate in `parent`, filling it.
    pub fn new(cx: &Context, parent: &ContainerVisual, look: Look) -> Result<Self> {
        let holder = cx.container(parent)?;
        let c = cx.ui.compositor();
        let rest = c.CreateSpriteVisual()?;
        let hover = c.CreateSpriteVisual()?;
        for s in [&rest, &hover] {
            s.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
            holder.Children()?.InsertAtTop(s)?;
        }
        hover.SetOpacity(0.0)?;
        let plate = Self {
            fade: Animated::new(cx.motion(), &hover.cast()?)?,
            holder,
            rest,
            hover,
            look: Cell::new(None),
        };
        plate.set_look(cx, look)?;
        Ok(plate)
    }

    pub fn visual(&self) -> &ContainerVisual {
        &self.holder
    }

    /// Draws it as `look`.
    pub fn set_look(&self, cx: &Context, look: Look) -> Result<()> {
        if self.look.replace(Some(look)) == Some(look) {
            return Ok(());
        }
        self.rest.SetBrush(&cx.plate(look, false)?)?;
        self.hover.SetBrush(&cx.plate(look, true)?)
    }

    /// Hovered or not, with `m.snap` unless `animate` is off.
    pub fn hover(&self, on: bool, animate: bool) -> Result<()> {
        self.fade
            .opacity(if on { 1.0 } else { 0.0 }, animate.then_some(SNAP))
    }

    pub fn shows_hover(&self) -> bool {
        self.fade.target(crate::motion::Prop::Opacity)[0] > 0.5
    }
}

/// Text and icons drawn into a surface the size of a frame: painted again
/// only when its owner says what it shows changed, or its size did.
///
/// Its text's ink is not clipped by the frame, as Windows' own is not by
/// its element's box: where a glyph reaches past it (an Arabic letter's
/// dots under the line, the marks over it), the surface reaches as far
/// past the frame, in whole pixels (see [`crate::clip`]). Its visual's
/// offset is still the frame's top-left corner (its anchor point is
/// there). A frame with no size shows nothing and is not painted.
pub struct Drawing {
    sprite: SpriteVisual,
    surface: Surface,
    /// The frame's size, DIPs.
    frame: Rc<Cell<(f32, f32)>>,
    /// How far the surface reaches past the frame, DIPs: left, top, right,
    /// bottom.
    bleed: Rc<Cell<[f32; 4]>>,
    /// Text scrolls in it: what passes the frame is out of view.
    clips: bool,
}

impl Drawing {
    pub fn new(
        cx: &Context,
        parent: &ContainerVisual,
        size: (f32, f32),
        paint: Paint,
    ) -> Result<Self> {
        let drawing = Self::make(&cx.ui, cx.scale, parent, size, paint, false)?;
        if cx.themed {
            text_shadow(&cx.ui, &drawing.sprite, true)?;
        }
        Ok(drawing)
    }

    /// One drawn at `scale` (pixels a DIP) without a widget's context.
    pub fn on(
        ui: &Ui,
        scale: f32,
        parent: &ContainerVisual,
        size: (f32, f32),
        paint: Paint,
    ) -> Result<Self> {
        Self::make(ui, scale, parent, size, paint, false)
    }

    /// One whose text scrolls in it (a field's): what passes its frame is
    /// out of view.
    pub fn scrolling(
        cx: &Context,
        parent: &ContainerVisual,
        size: (f32, f32),
        paint: Paint,
    ) -> Result<Self> {
        let drawing = Self::make(&cx.ui, cx.scale, parent, size, paint, true)?;
        if cx.themed {
            text_shadow(&cx.ui, &drawing.sprite, true)?;
        }
        Ok(drawing)
    }

    fn make(
        ui: &Ui,
        scale: f32,
        parent: &ContainerVisual,
        size: (f32, f32),
        paint: Paint,
        clips: bool,
    ) -> Result<Self> {
        let frame = Rc::new(Cell::new(size));
        let bleed = Rc::new(Cell::new([0.0; 4]));
        let (f, b) = (Rc::clone(&frame), Rc::clone(&bleed));
        let paint: Paint = Box::new(move |dc, _| {
            let (w, h) = f.get();
            if w <= 0.0 || h <= 0.0 {
                return Ok(());
            }
            let size = WinSize {
                Width: w,
                Height: h,
            };
            let [left, top, ..] = b.get();
            if left == 0.0 && top == 0.0 {
                return paint(dc, size);
            }
            let mut t = Matrix3x2::default();
            // SAFETY: drawing calls on a context in BeginDraw; the
            // transform is given back after.
            unsafe {
                dc.GetTransform(&mut t);
                dc.SetTransform(&(Matrix3x2::translation(left, top) * t));
            }
            let painted = paint(dc, size);
            // SAFETY: as above.
            unsafe { dc.SetTransform(&t) };
            painted
        });
        let surface = ui.surfaces().create(
            WinSize {
                Width: size.0.max(1.0),
                Height: size.1.max(1.0),
            },
            scale,
            paint,
        )?;
        surface.set_scrolls(clips);
        let sprite = ui.compositor().CreateSpriteVisual()?;
        sprite.SetBrush(surface.brush())?;
        sprite.SetSize(v2(size.0, size.1))?;
        parent.Children()?.InsertAtTop(&sprite)?;
        let me = Self {
            sprite,
            surface,
            frame,
            bleed,
            clips,
        };
        me.fit()?;
        Ok(me)
    }

    pub fn visual(&self) -> &SpriteVisual {
        &self.sprite
    }

    /// Its surface (painted again by its owner, as [`repaint`](Self::repaint)
    /// does but without reaching further past the frame).
    pub fn surface(&self) -> &Surface {
        &self.surface
    }

    /// Takes `size` (painted again when it changed).
    pub fn resize(&self, cx: &Context, size: (f32, f32)) -> Result<()> {
        self.resize_at(cx.scale, size)
    }

    /// Takes `size` at `scale` (painted again when it changed).
    pub fn resize_at(&self, scale: f32, size: (f32, f32)) -> Result<()> {
        self.frame.set(size);
        let now = self.surface.size();
        let new = self.surface_size();
        if (now.Width, now.Height) != (new.Width, new.Height) {
            self.surface.resize(new, scale)?;
            self.fit()?;
        }
        self.place_sprite()
    }

    /// What it shows changed.
    pub fn repaint(&self) -> Result<()> {
        self.surface.paint()?;
        self.fit()
    }

    /// The surface: the frame (at least a DIP) and what reaches past it.
    fn surface_size(&self) -> WinSize {
        let (w, h) = self.frame.get();
        let [left, top, right, bottom] = self.bleed.get();
        WinSize {
            Width: w.max(1.0) + left + right,
            Height: h.max(1.0) + top + bottom,
        }
    }

    fn place_sprite(&self) -> Result<()> {
        let (w, h) = self.frame.get();
        let [left, top, right, bottom] = self.bleed.get();
        let (sw, sh) = (w + left + right, h + top + bottom);
        self.sprite.SetSize(v2(sw, sh))?;
        let ratio = |part: f32, all: f32| if all > 0.0 { part / all } else { 0.0 };
        self.sprite
            .SetAnchorPoint(v2(ratio(left, sw), ratio(top, sh)))
    }

    /// Lets the surface reach as far past the frame as its text's ink did
    /// when it was last painted (whole pixels), painting it again if that
    /// changed.
    fn fit(&self) -> Result<()> {
        if self.clips {
            return Ok(());
        }
        let (w, h) = self.frame.get();
        let scale = self.surface.scale();
        let [left, top, ..] = self.bleed.get();
        // Past the frame by more than a hundredth of a pixel: whole pixels.
        let past = |dips: f32| ((dips * scale - 0.01).ceil().max(0.0)) / scale;
        let need = match self.surface.ink() {
            Some(ink) if w > 0.0 && h > 0.0 => {
                let (x, y) = (ink.x - left, ink.y - top);
                [past(-x), past(-y), past(x + ink.w - w), past(y + ink.h - h)]
            }
            _ => [0.0; 4],
        };
        if need == self.bleed.get() {
            return Ok(());
        }
        self.bleed.set(need);
        self.surface.resize(self.surface_size(), scale)?;
        self.place_sprite()
    }
}

/// What every widget that takes input has: its node; the visual that
/// shows it, which shrinks about its middle when pressed; its frame; and
/// its states.
pub struct Base {
    pub cx: Rc<Context>,
    pub node: NodeId,
    pub root: ContainerVisual,
    press: Animated,
    frame: Cell<Rect>,
    hovered: Cell<bool>,
    pressed: Cell<bool>,
    enabled: Cell<bool>,
    pin: Cell<Option<Pin>>,
    /// The window's ring goes round it, and a pinned focus's ring (off
    /// when the widget draws its own round a part of it).
    rings: Cell<bool>,
    /// It shrinks while pressed (off when a drag moves a part of it under
    /// the pointer: a slider's rail must stay where the pointer found it).
    shrinks: Cell<bool>,
    /// What keeps its size while the rest shrinks (a row's plate).
    whole: RefCell<Option<Animated>>,
    /// A control's Smoked micro-plate over a theme ([`Base::control`]).
    micro: Option<glass::Plate>,
    /// The focus ring of a pinned focus: (shape, its geometry, the corner
    /// radius of what it rings).
    ring: RefCell<
        Option<(
            ShapeVisual,
            CompositionRoundedRectangleGeometry,
            CompositionSpriteShape,
        )>,
    >,
    radius: Cell<f32>,
}

impl Base {
    pub fn new(cx: &Rc<Context>, node: NodeId, radius: f32) -> Result<Self> {
        let root = cx.ui.compositor().CreateContainerVisual()?;
        Ok(Self {
            press: Animated::new(cx.motion(), &root.cast()?)?,
            cx: Rc::clone(cx),
            node,
            root,
            frame: Cell::new(Rect::default()),
            hovered: Cell::new(false),
            pressed: Cell::new(false),
            enabled: Cell::new(true),
            pin: Cell::new(None),
            rings: Cell::new(true),
            shrinks: Cell::new(true),
            whole: RefCell::default(),
            ring: RefCell::default(),
            radius: Cell::new(radius),
            micro: None,
        })
    }

    /// A control's: over a theme (`04` S6) it sits on a Smoked
    /// micro-plate, glass of what lies under it in its window.
    pub fn control(cx: &Rc<Context>, node: NodeId, radius: f32) -> Result<Self> {
        let mut base = Self::new(cx, node, radius)?;
        if cx.themed {
            let plate = glass::Plate::new(
                &cx.ui,
                Material::new(Kind::Smoked),
                Backdrop::Window,
                radius,
                cx.theme,
                cx.scale,
            )?;
            plate.show_shadow(false)?;
            base.root.Children()?.InsertAtBottom(plate.visual())?;
            base.micro = Some(plate);
        }
        Ok(base)
    }

    /// No ring goes round it: it draws its own round a part of it (a
    /// slider's thumb).
    pub fn without_ring(&self) {
        self.rings.set(false);
    }

    /// It keeps its size while pressed: a drag moves a part of it, and the
    /// rest must not move under the pointer (a slider, as in Windows 11).
    pub fn without_shrink(&self) {
        self.shrinks.set(false);
    }

    /// `visual` (filling it) keeps its size while the rest of it shrinks
    /// when pressed: a row's plate stays flush with its group's edges while
    /// the row's content presses. It takes the inverse scale, with the same
    /// spring.
    pub fn keep_whole(&self, visual: &Visual) -> Result<()> {
        let r = self.frame.get();
        visual.SetCenterPoint(Vector3 {
            X: r.w / 2.0,
            Y: r.h / 2.0,
            Z: 0.0,
        })?;
        *self.whole.borrow_mut() = Some(Animated::new(self.cx.motion(), visual)?);
        Ok(())
    }

    /// Its scale `s`, and the inverse on what keeps its size.
    fn scale_to(&self, s: f32, spring: Option<Spring>) -> Result<()> {
        self.press.scale(Vector3 { X: s, Y: s, Z: 1.0 }, spring)?;
        if let Some(w) = self.whole.borrow().as_ref() {
            let k = 1.0 / s;
            w.scale(Vector3 { X: k, Y: k, Z: 1.0 }, spring)?;
        }
        Ok(())
    }

    /// Its scale while `down`.
    fn pressed_scale(&self, down: bool) -> f32 {
        if down && self.enabled() && self.shrinks.get() {
            PRESS_SCALE
        } else {
            1.0
        }
    }

    /// Puts its visual in `scene` and takes its frame.
    pub fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<Rect> {
        scene.show(tree, self.node, &self.root)?;
        self.place(tree)
    }

    /// Takes its frame from the last layout; returns it.
    pub fn place(&self, tree: &Tree) -> Result<Rect> {
        let r = tree.absolute(self.node);
        self.frame.set(r);
        if let Some(p) = &self.micro {
            p.set_size(&self.cx.ui, r.w, r.h)?;
        }
        let middle = Vector3 {
            X: r.w / 2.0,
            Y: r.h / 2.0,
            Z: 0.0,
        };
        self.root.SetCenterPoint(middle)?;
        if let Some(w) = self.whole.borrow().as_ref() {
            w.visual().SetCenterPoint(middle)?;
        }
        self.place_ring()?;
        Ok(r)
    }

    /// Its frame in the window, DIPs.
    pub fn frame(&self) -> Rect {
        self.frame.get()
    }

    /// Its size, DIPs.
    pub fn size(&self) -> (f32, f32) {
        let r = self.frame.get();
        (r.w, r.h)
    }

    /// `p` (in the window) from its own top left corner.
    pub fn local(&self, p: (f32, f32)) -> (f32, f32) {
        let r = self.frame.get();
        (p.0 - r.x, p.1 - r.y)
    }

    pub fn enabled(&self) -> bool {
        self.enabled.get()
    }

    /// Returns whether it changed; then the window needs a new map
    /// ([`Context::remap`]).
    pub fn set_enabled(&self, on: bool) -> Result<bool> {
        if self.enabled.replace(on) == on {
            return Ok(false);
        }
        if !on {
            self.hovered.set(false);
            self.press(false)?;
        }
        self.cx.remap();
        Ok(true)
    }

    /// Hovered by the pointer or pinned so.
    /// The pointer is on it (pinned pressed too: a press is under the
    /// pointer).
    pub fn hovered(&self) -> bool {
        self.enabled()
            && (self.hovered.get() || matches!(self.pin.get(), Some(Pin::Hover | Pin::Press)))
    }

    pub fn set_hovered(&self, on: bool) {
        self.hovered.set(on);
    }

    pub fn pinned(&self) -> Option<Pin> {
        self.pin.get()
    }

    /// Pressed or not: it shrinks about its middle with `m.snap`; with
    /// reduced motion at once.
    pub fn press(&self, on: bool) -> Result<()> {
        self.pressed.set(on);
        let s = self.pressed_scale(on || self.pin.get() == Some(Pin::Press));
        let spring = (!self.cx.motion().reduced()).then_some(SNAP);
        self.scale_to(s, spring)
    }

    pub fn pressed(&self) -> bool {
        self.enabled() && (self.pressed.get() || self.pin.get() == Some(Pin::Press))
    }

    /// Shows `pin` without the user; returns whether hover changed (the
    /// widget redraws its hover look).
    pub fn set_pin(&self, pin: Option<Pin>) -> Result<bool> {
        let before = self.hovered();
        self.pin.set(pin);
        let s = self.pressed_scale(self.pressed());
        self.scale_to(s, None)?;
        self.place_ring()?;
        Ok(before != self.hovered())
    }

    /// The corner radius of what the ring goes round.
    pub fn set_radius(&self, radius: f32) -> Result<()> {
        self.radius.set(radius);
        self.place_ring()
    }

    /// A pinned focus's ring: as the window's (`02` §4: 2 px of `accent`
    /// 2 px out, its corners following the element's).
    fn place_ring(&self) -> Result<()> {
        let on = self.rings.get() && self.pin.get() == Some(Pin::Focus);
        let mut ring = self.ring.borrow_mut();
        if !on {
            if let Some((v, _, _)) = ring.as_ref() {
                v.SetIsVisible(false)?;
            }
            return Ok(());
        }
        if ring.is_none() {
            let c = self.cx.ui.compositor();
            let visual = c.CreateShapeVisual()?;
            let geometry = c.CreateRoundedRectangleGeometry()?;
            let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
            shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(self.cx.accent))?)?;
            visual.Shapes()?.Append(&shape)?;
            self.root.Children()?.InsertAtTop(&visual)?;
            *ring = Some((visual, geometry, shape));
        }
        let Some((visual, geometry, shape)) = ring.as_ref() else {
            return Ok(());
        };
        let (w, h) = self.size();
        let px = 1.0 / self.cx.scale;
        let reach = (focus::GAP_PX + focus::RING_PX) * px;
        // The stroke is centred on the geometry's edge.
        let middle = (focus::GAP_PX + focus::RING_PX / 2.0) * px;
        visual.SetOffset(Vector3 {
            X: -reach,
            Y: -reach,
            Z: 0.0,
        })?;
        visual.SetSize(v2(w + 2.0 * reach, h + 2.0 * reach))?;
        geometry.SetOffset(v2(reach - middle, reach - middle))?;
        geometry.SetSize(v2(w + 2.0 * middle, h + 2.0 * middle))?;
        let corner = self.radius.get() + middle;
        geometry.SetCornerRadius(v2(corner, corner))?;
        shape.SetStrokeThickness(focus::RING_PX * px)?;
        visual.SetIsVisible(true)
    }

    /// Takes the hover and press events of its node: whether it was one.
    /// `hover` is told when hovering changed.
    pub fn pointer(&self, event: &Event, hover: impl FnOnce(bool) -> Result<()>) -> Result<bool> {
        match *event {
            Event::Hover(n, on) if n == self.node => {
                self.hovered.set(on);
                hover(self.hovered())?;
                Ok(true)
            }
            Event::Press(n, on) if n == self.node => {
                self.press(on)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// What its node takes: the defaults, its radius, whether it is
    /// enabled.
    pub fn interactive(&self) -> Interactive {
        Interactive {
            enabled: self.enabled(),
            radius: self.radius.get(),
            ring: self.rings.get(),
            ..Interactive::default()
        }
    }
}

/// Gives `sprite`'s drawing its 1-pixel soft shadow (text over a theme,
/// `04` S6: `02` §3's contact layer), or takes it away.
pub fn text_shadow(ui: &Ui, sprite: &SpriteVisual, on: bool) -> Result<()> {
    if !on {
        return sprite.SetShadow(None);
    }
    let shadow = ui.compositor().CreateDropShadow()?;
    shadow.SetSourcePolicy(CompositionDropShadowSourcePolicy::InheritFromVisualContent)?;
    shadow.SetBlurRadius(CONTACT.blur)?;
    shadow.SetOffset(v3(0.0, CONTACT.y))?;
    shadow.SetColor(ui_color(CONTACT.colour.with_alpha(1.0)))?;
    shadow.SetOpacity(CONTACT.colour.a)?;
    sprite.SetShadow(&shadow)
}

pub(crate) fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

pub(crate) fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

/// The whole of a surface of `size`.
pub fn full(size: WinSize) -> D2D_RECT_F {
    rect(0.0, 0.0, size.Width, size.Height)
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// One physical pixel, in DIPs.
pub fn pixel(dc: &ID2D1DeviceContext) -> f32 {
    let (mut x, mut y) = (96.0, 96.0);
    // SAFETY: reads the context's DPI into the two values.
    unsafe { dc.GetDpi(&mut x, &mut y) };
    96.0 / x
}

/// A rectangle with corners of these radii (top left, top right, bottom
/// right, bottom left).
fn rounded(dc: &ID2D1DeviceContext, r: D2D_RECT_F, corners: [f32; 4]) -> Result<ID2D1Geometry> {
    let [tl, tr, br, bl] = corners;
    let p = |x, y| Vector2 { X: x, Y: y };
    let arc = |to: Vector2, radius: f32| D2D1_ARC_SEGMENT {
        point: to,
        size: D2D_SIZE_F {
            width: radius,
            height: radius,
        },
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    };
    // SAFETY: Direct2D calls; the sink is closed before the geometry is
    // used.
    unsafe {
        let path = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(p(r.left + tl, r.top), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(p(r.right - tr, r.top));
        if tr > 0.0 {
            sink.AddArc(&arc(p(r.right, r.top + tr), tr));
        }
        sink.AddLine(p(r.right, r.bottom - br));
        if br > 0.0 {
            sink.AddArc(&arc(p(r.right - br, r.bottom), br));
        }
        sink.AddLine(p(r.left + bl, r.bottom));
        if bl > 0.0 {
            sink.AddArc(&arc(p(r.left, r.bottom - bl), bl));
        }
        sink.AddLine(p(r.left, r.top + tl));
        if tl > 0.0 {
            sink.AddArc(&arc(p(r.left + tl, r.top), tl));
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        path.cast()
    }
}

/// A rounded rectangle filled with `fill`, edged with one pixel of `line`.
pub fn plate(
    dc: &ID2D1DeviceContext,
    r: D2D_RECT_F,
    corners: [f32; 4],
    fill: Color,
    line: Option<Color>,
) -> Result<()> {
    let same = corners.iter().all(|&c| c == corners[0]);
    let px = pixel(dc);
    let i = px / 2.0;
    let edge = D2D_RECT_F {
        left: r.left + i,
        top: r.top + i,
        right: r.right - i,
        bottom: r.bottom - i,
    };
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&d2d(fill), None)?;
        if same {
            let c = corners[0];
            dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: r,
                    radiusX: c,
                    radiusY: c,
                },
                &brush,
            );
        } else {
            dc.FillGeometry(&rounded(dc, r, corners)?, &brush, None);
        }
        if let Some(line) = line {
            let brush = dc.CreateSolidColorBrush(&d2d(line), None)?;
            if same {
                let c = (corners[0] - i).max(0.0);
                dc.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: edge,
                        radiusX: c,
                        radiusY: c,
                    },
                    &brush,
                    px,
                    None,
                );
            } else {
                let inner = corners.map(|c| (c - i).max(0.0));
                dc.DrawGeometry(&rounded(dc, edge, inner)?, &brush, px, None);
            }
        }
    }
    Ok(())
}

/// The plate of a neutral control (a secondary button, a stepper, a
/// chip, a disclosure): `bg.overlay`, edged with `line.subtle`; disabled,
/// the edge alone, so it reads fainter than an enabled one (as Windows 11
/// draws a disabled control).
pub fn neutral(cx: &Context, corner: f32, enabled: bool) -> Look {
    use crate::tokens::BG_OVERLAY;
    let fill = if enabled {
        cx.colour(BG_OVERLAY)
    } else {
        CLEAR
    };
    Look::new(corner, fill, Some(cx.colour(LINE_SUBTLE)))
}

/// The plate of an input (a text field, a select, a hotkey field):
/// `bg.overlay` edged with `line.strong` (`02` §1 gives inputs that line);
/// disabled, a neutral control's edge alone.
pub fn input(cx: &Context, corner: f32, enabled: bool) -> Look {
    use crate::tokens::BG_OVERLAY;
    if enabled {
        Look::new(corner, cx.colour(BG_OVERLAY), Some(cx.colour(LINE_STRONG)))
    } else {
        neutral(cx, corner, false)
    }
}

/// A disabled filled control's plate (a primary or danger button; `02`
/// §5: no accent): `line.subtle` as its fill.
pub fn disabled(cx: &Context, corner: f32) -> Look {
    Look::new(corner, cx.colour(FILL_SUBTLE), None)
}

/// Text in a disabled control.
pub fn muted(cx: &Context) -> Color {
    cx.colour(TEXT_TERTIARY)
}

/// Draws `text` in `style` and `colour` on one line, its middle at
/// `centre`.
pub fn centred(
    cx: &Context,
    dc: &ID2D1DeviceContext,
    text: &str,
    style: Style,
    colour: Color,
    centre: (f32, f32),
) -> Result<()> {
    let layout = cx
        .text
        .layout(text, style, cx.para().single_line(), f32::INFINITY)?;
    let s = layout.size();
    let snap = |v: f32| {
        let px = pixel(dc);
        (v / px).round() * px
    };
    layout.draw(
        dc,
        snap(centre.0 - s.w / 2.0),
        snap(centre.1 - s.h / 2.0),
        colour,
    )
}

/// Draws `text` in `style` and `colour` on one line from `x` (its start
/// edge: the left, or the right right to left, of a box `width` wide), its
/// middle at `y`; it ends in an ellipsis past `room`.
#[allow(clippy::too_many_arguments)]
pub fn line(
    cx: &Context,
    dc: &ID2D1DeviceContext,
    text: &str,
    style: Style,
    colour: Color,
    x: f32,
    y: f32,
    room: f32,
    width: f32,
) -> Result<()> {
    line_set(cx, dc, text, style, cx.para(), colour, x, y, room, width)
}

/// [`line`] for a menu's or a list's words, which may be a name: in its own
/// direction ([`label_para`]), so its brackets and its order stay as
/// they are written.
#[allow(clippy::too_many_arguments)]
pub fn label_line(
    cx: &Context,
    dc: &ID2D1DeviceContext,
    text: &str,
    style: Style,
    colour: Color,
    x: f32,
    y: f32,
    room: f32,
    width: f32,
) -> Result<()> {
    let para = label_para(text, cx.reading());
    line_set(cx, dc, text, style, para, colour, x, y, room, width)
}

/// [`line`], set as `para` says besides (on one line still): struck
/// through, for one.
#[allow(clippy::too_many_arguments)]
pub fn line_set(
    cx: &Context,
    dc: &ID2D1DeviceContext,
    text: &str,
    style: Style,
    para: Para,
    colour: Color,
    x: f32,
    y: f32,
    room: f32,
    width: f32,
) -> Result<()> {
    let para = para.single_line();
    let measured = cx.text.layout(text, style, para, f32::INFINITY)?.size();
    let px = pixel(dc);
    let w = draw_width(measured.w, room, 1.0 / px);
    let layout = cx.text.layout(text, style, para, w)?;
    let snap = |v: f32| (v / px).round() * px;
    layout.draw(
        dc,
        snap(cx.x(x, w, width)),
        snap(y - measured.h / 2.0),
        colour,
    )
}

/// The middle at which `text` in `style`, on one line, stands on the
/// baseline of `beside` in `beside_style` drawn with its middle at `y`.
pub fn on_baseline(
    cx: &Context,
    text: &str,
    style: Style,
    beside: &str,
    beside_style: Style,
    y: f32,
) -> Result<f32> {
    let para = cx.para().single_line();
    let a = cx.text.layout(beside, beside_style, para, f32::INFINITY)?;
    let b = cx.text.layout(text, style, para, f32::INFINITY)?;
    let baseline = y - a.size().h / 2.0 + a.baseline();
    Ok(baseline - b.baseline() + b.size().h / 2.0)
}

/// The height of one line of `style`, DIPs.
pub fn line_height(cx: &Context, style: Style) -> f32 {
    cx.text
        .measure("Ag", style, cx.para().single_line(), f32::INFINITY)
        .map_or(style.step().line, |s| s.h)
}
