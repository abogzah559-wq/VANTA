//! The UI toolkit's Gallery: every part of `vanta-ui` on show, the surface
//! F1 is accepted on (`02` §7). A development build opens it with
//! `vanta --gallery`, and `--lang ar|en`, `--light` or `--page <name>`
//! after it; nothing else of VANTA starts. Its pages: Motion, Glass, Icons
//! and Micro, then the widgets' (`widgets`): Buttons, Choices, Segments,
//! Values, Progress, Labels, Settings and Messages (F1.8), Fields, Lists
//! and Dialogs (F1.9). What floats over a page (menus, lists, dialogs,
//! toasts) is in a [`Layer`] over it.
//!
//! The header switches the motion (as in Windows, reduced, full), the
//! theme, the language and the page; the page is built again for each. Under it a
//! counter reads the surfaces painted and the animations started in the
//! last second, its own painting left out. It is read four times a second
//! only while something changes, so at rest it reads 0 and 0 and nothing
//! runs.
//!
//! The switches and the cards take the pointer and the keyboard: hovered,
//! a border of `line.strong` and 3 % more white fade in; pressed, they
//! shrink to 0.97 with `m.snap`; Tab walks them, Enter or Space invokes,
//! and Alt shows their access keys, taken from their names.
//!
//! `#![allow(unsafe_code)]`: Direct2D drawing calls.
#![allow(unsafe_code)]

mod glass;
mod icons;
mod micro;
mod motion;
mod widgets;

pub use micro::State as MicroState;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::access::{Snapshot, Words};
use vanta_ui::glass::State as GlassState;
use vanta_ui::input::{access_keys, Event, Interactive, Map, Mods};
use vanta_ui::layout::{
    Align, Direction, Insets, Justify, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree,
};
use vanta_ui::motion::{Animated, Motion, SNAP};
use vanta_ui::scene::Scene;
use vanta_ui::surface::{d2d, Paint, Surface};
use vanta_ui::text::{draw_width, Para, Style, Text, TextAlign};
use vanta_ui::tokens::motion::PRESS_SCALE;
use vanta_ui::tokens::{
    radius, space, Color, Theme, Token, BG_OVERLAY, BG_RAISED, HOVER_LIFT, LINE_STRONG,
    LINE_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY,
};
use vanta_ui::widgets::layer::Layer;
use vanta_ui::widgets::{Access, Context as WidgetContext, Drawing, Role as AccessRole};
use vanta_ui::{Ui, Window, WindowOptions};
use windows::core::{Interface, Result};
use windows::Foundation::Size as WinSize;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ROUNDED_RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
};
use windows::UI::Composition::{
    CompositionNineGridBrush, CompositionStretch, ContainerVisual, SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use crate::i18n::{is_arabic, set_language, tr, trf};

/// The main window's size (`02` §8).
const SIZE: (f32, f32) = (1120.0, 740.0);
/// A switch in the header: its height and the space beside its text.
const SWITCH_HEIGHT: f32 = 32.0;
const SWITCH_PADDING: f32 = space::SCALE[3];
/// The counter is read every quarter of a second, over the last four.
const QUARTER: Duration = Duration::from_millis(250);
const QUARTERS: usize = 4;
/// Rounds of widgets' changes run in one turn: a change, then what its
/// layout asked for (see `Gallery::run_jobs`).
const JOB_ROUNDS: usize = 4;

/// A page of the Gallery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Motion,
    Glass,
    Icons,
    Micro,
    Buttons,
    Choices,
    Segments,
    Values,
    Progress,
    Labels,
    Settings,
    Messages,
    Fields,
    Lists,
    Dialogs,
    Long,
    Colours,
    Shortcuts,
    Preview,
    Charts,
    Sidebar,
    TitleBar,
    Wizard,
}

impl Which {
    /// Every page, in the page switch's order.
    pub const ALL: [Which; 23] = [
        Which::Motion,
        Which::Glass,
        Which::Icons,
        Which::Micro,
        Which::Buttons,
        Which::Choices,
        Which::Segments,
        Which::Values,
        Which::Progress,
        Which::Labels,
        Which::Settings,
        Which::Messages,
        Which::Fields,
        Which::Lists,
        Which::Dialogs,
        Which::Long,
        Which::Colours,
        Which::Shortcuts,
        Which::Preview,
        Which::Charts,
        Which::Sidebar,
        Which::TitleBar,
        Which::Wizard,
    ];

    /// Its name after `--page`.
    pub fn arg(self) -> &'static str {
        match self {
            Which::Motion => "motion",
            Which::Glass => "glass",
            Which::Icons => "icons",
            Which::Micro => "micro",
            Which::Buttons => "buttons",
            Which::Choices => "choices",
            Which::Segments => "segments",
            Which::Values => "values",
            Which::Progress => "progress",
            Which::Labels => "labels",
            Which::Settings => "settings",
            Which::Messages => "messages",
            Which::Fields => "fields",
            Which::Lists => "lists",
            Which::Dialogs => "dialogs",
            Which::Long => "long",
            Which::Colours => "colours",
            Which::Shortcuts => "shortcuts",
            Which::Preview => "preview",
            Which::Charts => "charts",
            Which::Sidebar => "sidebar",
            Which::TitleBar => "titlebar",
            Which::Wizard => "wizard",
        }
    }

    /// One of the widgets' pages.
    pub fn widgets(self) -> bool {
        !matches!(
            self,
            Which::Motion | Which::Glass | Which::Icons | Which::Micro
        )
    }

    /// The height of the window's own title bar on this page (none: the
    /// page has Windows' own).
    pub fn title_bar(self) -> Option<f32> {
        (self == Which::TitleBar).then_some(vanta_ui::tokens::title_bar::HEIGHT)
    }

    /// What it shows scrolls in a view down to the window's foot (the
    /// Preview page's options, the Icons page's cards).
    pub fn scrolls(self) -> bool {
        matches!(self, Which::Preview | Which::Icons)
    }

    fn next(self) -> Which {
        let i = Which::ALL.iter().position(|&w| w == self).unwrap_or(0);
        Which::ALL[(i + 1) % Which::ALL.len()]
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Which::Motion => tr("Motion"),
            Which::Glass => tr("Glass materials"),
            Which::Icons => tr("Icons"),
            Which::Micro => tr("Micro-interactions"),
            Which::Buttons => tr("Buttons"),
            Which::Choices => tr("Choices"),
            Which::Segments => tr("Segments and tabs"),
            Which::Values => tr("Values"),
            Which::Progress => tr("Progress"),
            Which::Labels => tr("Labels"),
            Which::Settings => tr("Settings rows"),
            Which::Messages => tr("Messages"),
            Which::Fields => tr("Text fields"),
            Which::Lists => tr("Menus and lists"),
            Which::Dialogs => tr("Dialogs and toasts"),
            Which::Long => tr("Long lists"),
            Which::Colours => tr("Colours"),
            Which::Shortcuts => tr("Shortcuts"),
            Which::Preview => tr("Preview"),
            Which::Charts => tr("Charts"),
            Which::Sidebar => tr("Sidebar"),
            Which::TitleBar => tr("Title bar"),
            Which::Wizard => tr("Wizard"),
        }
    }

    fn about(self) -> &'static str {
        match self {
            Which::Motion => tr("Every movement is a spring. Choose a card to set it moving."),
            Which::Glass => tr("Five glass materials and Solid over the same test pattern. Choose a card to start or stop the pattern."),
            Which::Icons => tr("Lucide icons drawn with Direct2D, one stroke at every size."),
            Which::Micro => tr("Small movements that answer what you do. Try each card with the pointer or the keyboard."),
            Which::Buttons => tr("Four kinds of button, at two sizes, with a label, an icon or both."),
            Which::Choices => tr("Switches, check boxes and radio buttons, in every state."),
            Which::Segments => tr("One choice of a few: the indicator travels to it."),
            Which::Values => tr("Sliders and steppers for numbers."),
            Which::Progress => tr("Bars, rings, spinners and placeholders for what takes time."),
            Which::Labels => tr("Badges, chips, key caps and tooltips."),
            Which::Settings => tr("Groups of settings, and what folds away under a title."),
            Which::Messages => tr("Banners for what needs attention, and a page with nothing on it yet."),
            Which::Fields => tr("Fields to type in, and a line under each that says what to know or what is wrong."),
            Which::Lists => tr("Choose from a list, type to narrow it, or open a menu of actions."),
            Which::Dialogs => tr("What opens over the page: a popover, dialogs, a side sheet and toasts."),
            Which::Long => tr("300 rows and 300 cells: only those near the view are made, and reused as you scroll."),
            Which::Colours => tr("Colours to choose from, and a picker for any other."),
            Which::Shortcuts => tr("A field that takes a shortcut when its keys are pressed."),
            Which::Preview => tr("A live preview of a page's look, kept in view while the options scroll."),
            Which::Charts => tr("Sparklines, a line chart, meters and gauges, of made-up readings."),
            Which::Sidebar => tr("The app's pages in groups; it collapses to its icons."),
            // Windows 10 has no snap layouts.
            Which::TitleBar if crate::tweaks::is_windows_11() => {
                tr("The window's own title bar, with Windows' snap layouts on its maximise button.")
            }
            Which::TitleBar => tr("The window's own title bar."),
            Which::Wizard => tr("A task in steps, one at a time, with its progress above."),
        }
    }
}

/// How the Gallery opens.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub arabic: bool,
    pub theme: Theme,
    pub page: Which,
    /// Its top-left corner in physical pixels, shown without taking the
    /// focus (tests); where Windows puts new windows when none.
    pub corner: Option<(i32, i32)>,
    /// A scale of its own (render tests; see `WindowOptions::scale`).
    pub scale: Option<f32>,
}

impl Options {
    /// From the arguments after `--gallery`: `--lang ar|en`, `--light`,
    /// `--page <name>` (see [`Which::arg`]).
    pub fn from_args(args: &[String]) -> Self {
        let after = |flag: &str| {
            args.iter()
                .position(|a| a == flag)
                .and_then(|i| args.get(i + 1))
        };
        let lang = after("--lang");
        Self {
            arabic: lang.map_or_else(is_arabic, |l| l != "en"),
            theme: if args.iter().any(|a| a == "--light") {
                Theme::Light
            } else {
                Theme::Dark
            },
            page: after("--page")
                .and_then(|name| Which::ALL.into_iter().find(|w| w.arg() == name))
                .unwrap_or(Which::Motion),
            corner: None,
            scale: None,
        }
    }
}

/// Opens the Gallery on this thread and runs until it is closed.
pub fn run(options: Options) -> Result<()> {
    let ui = Ui::new()?;
    let gallery = Gallery::open(&ui, options)?;
    let quit = Rc::clone(&ui);
    gallery.window().on_closed(move || quit.quit());
    ui.run()
}

/// The Gallery's window and the page it shows.
#[derive(Clone)]
pub struct Gallery(Rc<Inner>);

struct Inner {
    ui: Rc<Ui>,
    window: Window,
    text: Rc<Text>,
    /// Holds the page's visuals, above the window's background.
    content: ContainerVisual,
    arabic: Cell<bool>,
    theme: Cell<Theme>,
    which: Cell<Which>,
    shown: RefCell<Option<Shown>>,
    /// Whether motion was reduced when the page was built: the note under
    /// the header says which.
    built_reduced: Cell<bool>,
    /// How glass was drawn when the Glass page was built: its note says.
    built_glass: Cell<Option<GlassState>>,
    /// Glass's state is followed (from the first Glass page on).
    glass_watched: Cell<bool>,
    counter: Counter,
}

/// What is on show.
struct Shown {
    tree: Tree,
    scene: Scene,
    scale: f32,
    drawn: Vec<Drawn>,
    /// The switches: motion, theme, language, page.
    switches: [NodeId; 4],
    page: Page,
    /// What takes input: the switches, then the cards.
    controls: Vec<(Role, Control)>,
    interactive: HashMap<NodeId, Interactive>,
    /// The note under the header.
    note: &'static str,
    /// What the header and the cards are to assistive technology (the
    /// counter aside: its reading changes).
    access: Vec<Access>,
    counter: NodeId,
    /// What the page's widgets are made with: it brings their changes of
    /// the tree.
    cx: Rc<WidgetContext>,
    /// What floats over the page: menus, lists, dialogs, toasts.
    layer: Layer,
    _plates: Vec<Plates>,
}

/// The page on show.
enum Page {
    Motion(motion::Page),
    Glass(glass::Page),
    /// Its cards, and the view they scroll in.
    Icons(icons::Page, widgets::Page),
    Micro(micro::Page),
    Widgets(widgets::Page),
}

impl Page {
    /// The toolkit's widgets on it.
    fn widgets(&self) -> Option<&widgets::Page> {
        match self {
            Page::Icons(_, p) | Page::Widgets(p) => Some(p),
            _ => None,
        }
    }

    fn cards(&self) -> Vec<NodeId> {
        match self {
            Page::Motion(p) => p.cards().to_vec(),
            Page::Glass(p) => p.cards(),
            Page::Icons(p, _) => p.cards(),
            Page::Micro(p) => p.cards(),
            Page::Widgets(_) => Vec::new(),
        }
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        match self {
            Page::Motion(p) => p.place(tree),
            Page::Glass(p) => p.place(tree),
            Page::Micro(p) => p.place(tree),
            Page::Icons(_, p) | Page::Widgets(p) => p.place(tree),
        }
    }

    fn invoke(&self, i: usize) -> Result<()> {
        match self {
            Page::Motion(p) => p.invoke(i),
            Page::Glass(p) => p.invoke(i),
            Page::Icons(..) | Page::Widgets(_) => Ok(()),
            Page::Micro(p) => p.input(i, micro::Input::Invoke),
        }
    }

    /// What card `i` takes from the window's input beyond a click.
    fn interact(&self, i: usize, what: &mut Interactive) {
        if let Page::Micro(p) = self {
            p.interact(i, what);
        }
    }

    /// Whether card `i` shrinks when pressed.
    fn pressable(&self, i: usize) -> bool {
        match self {
            Page::Micro(p) => p.pressable(i),
            _ => true,
        }
    }
}

/// What an element that takes input is on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// Motion, theme, language.
    Switch(usize),
    /// In the page's order.
    Card(usize),
}

/// The counter under the header (see the module).
#[derive(Default)]
struct Counter {
    reading: Rc<RefCell<String>>,
    /// The numbers it reads.
    numbers: Cell<(u64, u64)>,
    surface: RefCell<Option<Surface>>,
    /// Paints and animations started at the last reading.
    since: Cell<(u64, u64)>,
    /// What each of the last [`QUARTERS`] readings added.
    quarters: RefCell<VecDeque<(u64, u64)>>,
    ticking: Cell<bool>,
}

impl Gallery {
    /// Opens the Gallery's window on the UI thread.
    pub fn open(ui: &Rc<Ui>, options: Options) -> Result<Self> {
        set_language(if options.arabic { "ar" } else { "en" });
        let window = Window::new(
            ui,
            &WindowOptions {
                title: tr("VANTA Gallery"),
                size: SIZE,
                position: options.corner,
                quiet: options.corner.is_some(),
                theme: options.theme,
                title_bar: options.page.title_bar(),
                scale: options.scale,
                hidden: false,
                fixed: false,
            },
        )?;
        let content = ui.compositor().CreateContainerVisual()?;
        window.root().Children()?.InsertAtTop(&content)?;
        let gallery = Self(Rc::new(Inner {
            ui: Rc::clone(ui),
            window,
            text: ui.text()?,
            content,
            arabic: Cell::new(options.arabic),
            theme: Cell::new(options.theme),
            which: Cell::new(options.page),
            shown: RefCell::new(None),
            built_reduced: Cell::new(ui.motion().reduced()),
            built_glass: Cell::new(None),
            glass_watched: Cell::new(false),
            counter: Counter::default(),
        }));
        gallery.build()?;

        let me = Rc::downgrade(&gallery.0);
        gallery.0.window.set_layout(move |_| {
            if let Some(inner) = me.upgrade() {
                let _ = Gallery(inner).relayout();
            }
        });
        let me = Rc::downgrade(&gallery.0);
        gallery.0.window.on_input(move |_, event| {
            if let Some(inner) = me.upgrade() {
                let _ = Gallery(inner).input(event);
            }
        });
        let me = Rc::downgrade(&gallery.0);
        gallery.0.window.set_access(move || {
            let inner = me.upgrade()?;
            Gallery(inner).snapshot()
        });
        let me = Rc::downgrade(&gallery.0);
        ui.motion().watch(move || {
            if let Some(inner) = me.upgrade() {
                Gallery(inner).motion_changed();
            }
        });
        Ok(gallery)
    }

    pub fn window(&self) -> &Window {
        &self.0.window
    }

    /// What the counter reads now.
    pub fn reading(&self) -> String {
        self.0.counter.reading.borrow().clone()
    }

    /// The note under the header.
    pub fn note(&self) -> Option<&'static str> {
        self.0.shown.borrow().as_ref().map(|s| s.note)
    }

    /// On the Glass page, whether its pattern is sliding.
    pub fn glass_playing(&self) -> Option<bool> {
        match &self.0.shown.borrow().as_ref()?.page {
            Page::Glass(p) => Some(p.playing()),
            _ => None,
        }
    }

    /// On the Micro page, what it shows.
    pub fn micro(&self) -> Option<MicroState> {
        match &self.0.shown.borrow().as_ref()?.page {
            Page::Micro(p) => p.state().ok(),
            _ => None,
        }
    }

    /// On the Micro page, where its magnetic buttons are, the start one
    /// first, in DIPs.
    pub fn micro_buttons(&self) -> Vec<Rect> {
        let shown = self.0.shown.borrow();
        let Some(shown) = shown.as_ref() else {
            return Vec::new();
        };
        let Page::Micro(p) = &shown.page else {
            return Vec::new();
        };
        let (node, buttons) = p.magnets();
        let card = shown.tree.absolute(node);
        buttons
            .into_iter()
            .map(|(x, y, side)| Rect::new(card.x + x, card.y + y, side, side))
            .collect()
    }

    /// The counter is still being read.
    pub fn counting(&self) -> bool {
        self.0.counter.ticking.get()
    }

    /// Where the page's cards are, in DIPs: a click in one sets it moving.
    pub fn cards(&self) -> Vec<Rect> {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map(|s| {
                s.page
                    .cards()
                    .into_iter()
                    .map(|n| s.tree.absolute(n))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Where the switches are (motion, theme, language, page), in DIPs.
    pub fn switches(&self) -> Vec<Rect> {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map(|s| s.switches.map(|n| s.tree.absolute(n)).to_vec())
            .unwrap_or_default()
    }

    /// Clicks at (`x`, `y`) DIPs: the pointer comes there and the primary
    /// button goes down and up, as the window hears it from the mouse.
    pub fn click(&self, x: f32, y: f32) -> Result<()> {
        let Some(hwnd) = self.0.window.hwnd() else {
            return Ok(());
        };
        let s = self.0.window.scale();
        let (x, y) = ((x * s).round() as i32, (y * s).round() as i32);
        let at = LPARAM(((y as u16 as isize) << 16) | (x as u16 as isize));
        // SAFETY: messages to this thread's window, handled before the
        // calls return.
        unsafe {
            SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(at));
            SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(at));
            SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(at));
        }
        Ok(())
    }

    /// What the window's input says.
    fn input(&self, event: &Event) -> Result<()> {
        // The widgets' pages: the widgets take what is theirs.
        let widgets = match self.0.shown.borrow().as_ref().map(|s| &s.page) {
            Some(page) => page.widgets().cloned(),
            None => None,
        };
        if let Some(page) = widgets {
            if page.input(&self.0.window, event)? {
                self.count();
                return Ok(());
            }
        }
        self.page_input(event)?;
        match *event {
            Event::Hover(node, on) => {
                if let Some(c) = self.control(node) {
                    c.hover(on, true)?;
                }
            }
            Event::Press(node, on) => {
                if let Some(c) = self.control(node) {
                    if self.pressable(node) {
                        c.press(on, true, self.0.ui.motion())?;
                    }
                }
                self.count();
            }
            Event::Invoke(node, _) => match self.role(node) {
                Some(Role::Switch(i)) => self.switch(i)?,
                Some(Role::Card(i)) => {
                    if let Some(shown) = self.0.shown.borrow().as_ref() {
                        shown.page.invoke(i)?;
                    }
                    self.count();
                }
                None => {}
            },
            _ => {}
        }
        Ok(())
    }

    /// The Micro page's cards hear more than a click: the pointer over
    /// them, presses, drags, keys and the focus. (Clicks go to
    /// [`Page::invoke`].)
    fn page_input(&self, event: &Event) -> Result<()> {
        let shown = self.0.shown.borrow();
        let Some(shown) = shown.as_ref() else {
            return Ok(());
        };
        let Page::Micro(page) = &shown.page else {
            return Ok(());
        };
        let (node, input) = match *event {
            Event::Hover(n, on) => (n, micro::Input::Hover(on)),
            Event::Pointer(n, (x, y)) => {
                let r = shown.tree.absolute(n);
                (n, micro::Input::Pointer((x - r.x, y - r.y)))
            }
            Event::Press(n, on) => (n, micro::Input::Press(on)),
            Event::Focus(n, on) => (n, micro::Input::Focus(on && self.0.window.ring().is_some())),
            Event::DragStart(n) => (n, micro::Input::DragStart),
            Event::Drag(n, (dx, _)) => (n, micro::Input::Drag(dx)),
            Event::DragEnd(n, cancelled) => (n, micro::Input::DragEnd(cancelled)),
            Event::Key(Some(n), chord) if chord.mods == Mods::NONE => {
                (n, micro::Input::Key(chord.key))
            }
            _ => return Ok(()),
        };
        let card = shown
            .controls
            .iter()
            .find(|(_, c)| c.node == node)
            .and_then(|&(r, _)| match r {
                Role::Card(i) => Some(i),
                Role::Switch(_) => None,
            });
        if let Some(i) = card {
            page.input(i, input)?;
        }
        Ok(())
    }

    /// Whether `node` shrinks when pressed.
    fn pressable(&self, node: NodeId) -> bool {
        match self.role(node) {
            Some(Role::Card(i)) => self
                .0
                .shown
                .borrow()
                .as_ref()
                .is_none_or(|s| s.page.pressable(i)),
            _ => true,
        }
    }

    fn role(&self, node: NodeId) -> Option<Role> {
        let shown = self.0.shown.borrow();
        let shown = shown.as_ref()?;
        shown
            .controls
            .iter()
            .find(|(_, c)| c.node == node)
            .map(|&(r, _)| r)
    }

    /// A handle to the control of `node`.
    fn control(&self, node: NodeId) -> Option<Control> {
        let shown = self.0.shown.borrow();
        let shown = shown.as_ref()?;
        shown
            .controls
            .iter()
            .find(|(_, c)| c.node == node)
            .map(|(_, c)| c.clone())
    }

    /// Switch `i` was invoked: the next motion, the other theme, the other
    /// language, the next page.
    fn switch(&self, i: usize) -> Result<()> {
        let inner = &self.0;
        match i {
            0 => {
                let motion = inner.ui.motion();
                motion.force_reduced(match motion.forced() {
                    None => Some(true),
                    Some(true) => Some(false),
                    Some(false) => None,
                });
                self.build()?;
            }
            1 => {
                let theme = match inner.theme.get() {
                    Theme::Dark => Theme::Light,
                    Theme::Light => Theme::Dark,
                };
                inner.theme.set(theme);
                inner.window.set_theme(theme)?;
                self.build()?;
            }
            2 => {
                let arabic = !inner.arabic.get();
                inner.arabic.set(arabic);
                set_language(if arabic { "ar" } else { "en" });
                inner.window.set_title(tr("VANTA Gallery"))?;
                self.build()?;
            }
            _ => {
                let next = inner.which.get().next();
                inner.which.set(next);
                inner.window.set_title_bar(next.title_bar())?;
                self.build()?;
            }
        }
        self.count();
        Ok(())
    }

    /// Builds the page again from nothing; the focus stays on what had it.
    fn build(&self) -> Result<()> {
        let inner = &self.0;
        let before = inner.ui.surfaces().redraws();
        let focused = inner.window.focused().and_then(|n| self.role(n));
        // The Glass page's pattern stays as it was, unless reduced motion
        // is what changed: then it starts as reduced motion has it.
        let was_playing = match inner.shown.borrow().as_ref().map(|s| &s.page) {
            Some(Page::Glass(p)) => Some(p.playing()),
            _ => None,
        };
        // The page before goes with its visuals, surfaces and animations.
        inner.shown.borrow_mut().take();
        inner.content.Children()?.RemoveAll()?;
        let motion = inner.ui.motion();
        let kit = Kit {
            ui: Rc::clone(&inner.ui),
            text: Rc::clone(&inner.text),
            theme: inner.theme.get(),
            direction: if inner.arabic.get() {
                Direction::Rtl
            } else {
                Direction::Ltr
            },
            scale: inner.window.scale(),
            cards: RefCell::default(),
        };

        let which = inner.which.get();
        let mut tree = Tree::new();
        let title = kit.label(&mut tree, which.title(), Style::DISPLAY);
        let about = kit.label(&mut tree, which.about(), Style::BODY);
        let titles = tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[1]).align(Align::Start)),
            Props::flex(1.0),
        );
        tree.append(titles, title);
        tree.append(titles, about);
        let names = [
            motion_name(motion),
            match kit.theme {
                Theme::Dark => tr("Dark"),
                Theme::Light => tr("Light"),
            },
            if inner.arabic.get() {
                tr("Arabic")
            } else {
                tr("English")
            },
            page_name(which),
        ];
        let switches = names.map(|name| kit.switch(&mut tree, name));
        let row = tree.add(
            Kind::Stack(Stack::row().gap(space::SCALE[2])),
            Props::default(),
        );
        for s in switches {
            tree.append(row, s);
        }
        let header = tree.add(
            Kind::Stack(Stack::row().gap(space::CARD_GAP).align(Align::Start)),
            Props::default(),
        );
        tree.append(header, titles);
        tree.append(header, row);

        let glass_state = match which {
            Which::Glass => Some(self.glass_state()?),
            _ => None,
        };
        let note_text = match glass_state {
            Some(state) => glass_note(state),
            None => note_text(motion),
        };
        let note = kit.label(&mut tree, note_text, Style::CAPTION);
        // As wide as it will ever be, so a new reading lays nothing out.
        let widest = inner.text.measure(
            &reading(999, 999),
            Style::CAPTION,
            kit.para(),
            f32::INFINITY,
        )?;
        let counter = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(widest.w.ceil(), widest.h))),
            Props::default(),
        );
        let status = tree.add(
            Kind::Stack(
                Stack::row()
                    .gap(space::CARD_GAP)
                    .justify(Justify::SpaceBetween)
                    .align(Align::Center),
            ),
            Props::default(),
        );
        tree.append(status, note);
        tree.append(status, counter);

        let page_node = tree.add(
            Kind::Stack(Stack::column().gap(space::CARD_GAP)),
            Props::flex(1.0),
        );
        enum Nodes {
            Motion(motion::Nodes),
            Glass(glass::Nodes),
            Icons(icons::Nodes, widgets::Nodes),
            Micro(micro::Nodes),
            Widgets(widgets::Nodes),
        }
        // The widgets' pages: their widgets are made with this, and say
        // through it when what takes input changed.
        let cx = WidgetContext::new(&inner.ui, kit.theme, kit.direction, kit.scale)?;
        let me = Rc::downgrade(&self.0);
        cx.on_remap(move || {
            if let Some(inner) = me.upgrade() {
                let _ = Gallery(inner).map();
            }
        });
        let me = Rc::downgrade(&self.0);
        cx.on_tree(move || {
            if let Some(inner) = me.upgrade() {
                if let Err(e) = Gallery(inner).run_jobs() {
                    eprintln!("{e}");
                }
            }
        });
        let layer = Layer::new(&cx, &mut tree)?;
        // Where a page puts the window's own title bar, over the page.
        let top = tree.add(Kind::Overlay, Props::default());
        let nodes = match which {
            Which::Motion => Nodes::Motion(motion::Page::nodes(&mut tree, page_node)),
            Which::Glass => Nodes::Glass(glass::Page::nodes(&mut tree, page_node)),
            Which::Icons => {
                let content = tree.add(
                    Kind::Stack(Stack::column().gap(space::CARD_GAP)),
                    Props::default(),
                );
                let cards = icons::Page::nodes(&mut tree, content);
                let view = widgets::Page::icons_view(
                    &kit, &cx, &layer, &mut tree, page_node, top, content,
                )?;
                Nodes::Icons(cards, view)
            }
            Which::Micro => Nodes::Micro(micro::Page::nodes(&mut tree, page_node)),
            _ => Nodes::Widgets(widgets::Page::nodes(
                &kit, &cx, &layer, &mut tree, page_node, top, which,
            )?),
        };
        let column = tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[6])),
            Props::default(),
        );
        for n in [header, status, page_node] {
            tree.append(column, n);
        }
        let page_root = tree.add(
            Kind::Padding(Insets {
                top: space::PAGE_GUTTER + which.title_bar().unwrap_or(0.0),
                // A page whose options scroll leaves its foot to their
                // view, which goes down to the window's edge as Windows'
                // pages do and holds the gutter itself.
                bottom: if which.scrolls() {
                    0.0
                } else {
                    space::PAGE_GUTTER
                },
                ..Insets::all(space::PAGE_GUTTER)
            }),
            Props::default(),
        );
        tree.append(page_root, column);
        // The page, over it its title bar, and over them what floats.
        let root = tree.add(Kind::Overlay, Props::default());
        tree.append(root, page_root);
        tree.append(root, top);
        tree.append(root, layer.node());
        tree.set_root(root);
        let (w, h) = inner.window.size();
        tree.layout(Size::new(w, h), kit.scale, kit.direction);
        tree.take_changed();

        let mut scene = Scene::new(inner.content.clone());
        let mut drawn = Vec::new();
        let switch_plates = kit.plates(radius::SM, BG_OVERLAY)?;
        let card_plates = kit.plates(radius::LG, BG_RAISED)?;
        let mut controls = Vec::new();
        drawn.push(kit.draw(
            &tree,
            &mut scene,
            title,
            kit.text(which.title(), Style::DISPLAY, TEXT_PRIMARY),
        )?);
        drawn.push(kit.draw(
            &tree,
            &mut scene,
            about,
            kit.text(which.about(), Style::BODY, TEXT_SECONDARY),
        )?);
        for (i, (node, name)) in switches.into_iter().zip(names).enumerate() {
            let (d, c) = kit.control(
                &tree,
                &mut scene,
                node,
                kit.switch_paint(name),
                &switch_plates,
            )?;
            drawn.push(d);
            controls.push((Role::Switch(i), c));
        }
        drawn.push(kit.draw(
            &tree,
            &mut scene,
            note,
            kit.text(note_text, Style::CAPTION, TEXT_SECONDARY),
        )?);
        // In the language of the page.
        let (redraws, animations) = inner.counter.numbers.get();
        *inner.counter.reading.borrow_mut() = reading(redraws, animations);
        let reading = Rc::clone(&inner.counter.reading);
        let text = Rc::clone(&inner.text);
        // At the end edge of its box.
        let para = kit.para().single_line().align(TextAlign::End);
        let colour = TEXT_SECONDARY.get(kit.theme);
        let counted = kit.draw(
            &tree,
            &mut scene,
            counter,
            Box::new(move |dc, size| {
                text.layout(&reading.borrow(), Style::CAPTION, para, size.Width)?
                    .draw(dc, 0.0, 0.0, colour)
            }),
        )?;
        *inner.counter.surface.borrow_mut() = Some(counted.surface.clone());
        drawn.push(counted);
        // Before the widgets that float in it; raised over the page below.
        layer.show(&tree, &mut scene)?;
        let (page, cards, titles) = match nodes {
            Nodes::Motion(nodes) => {
                let (page, cards) =
                    motion::Page::show(&kit, &tree, &mut scene, &mut drawn, nodes, &card_plates)?;
                (Page::Motion(page), cards, motion::Page::titles().to_vec())
            }
            Nodes::Glass(nodes) => {
                let playing = match was_playing {
                    Some(playing) if inner.built_reduced.get() == motion.reduced() => playing,
                    _ => !motion.reduced(),
                };
                let (page, cards) = glass::Page::show(
                    &kit,
                    &tree,
                    &mut scene,
                    &mut drawn,
                    nodes,
                    &card_plates,
                    playing,
                )?;
                (Page::Glass(page), cards, glass::Page::titles())
            }
            Nodes::Icons(nodes, view) => {
                // The view first: it holds the cards.
                let view = widgets::Page::show(
                    &kit,
                    &cx,
                    &tree,
                    &mut scene,
                    &mut drawn,
                    view,
                    &inner.content,
                )?;
                let page = icons::Page::show(&kit, &tree, &mut scene, &mut drawn, nodes)?;
                (Page::Icons(page, view), Vec::new(), Vec::new())
            }
            Nodes::Micro(nodes) => {
                let (page, cards) =
                    micro::Page::show(&kit, &tree, &mut scene, &mut drawn, nodes, &card_plates)?;
                (Page::Micro(page), cards, micro::Page::titles())
            }
            Nodes::Widgets(nodes) => {
                let page = widgets::Page::show(
                    &kit,
                    &cx,
                    &tree,
                    &mut scene,
                    &mut drawn,
                    nodes,
                    &inner.content,
                )?;
                (Page::Widgets(page), Vec::new(), Vec::new())
            }
        };
        controls.extend(
            cards
                .into_iter()
                .enumerate()
                .map(|(i, c)| (Role::Card(i), c)),
        );
        layer.raise()?;

        // Access keys from the names on show, the switches' first.
        let labels: Vec<&str> = names.iter().chain(titles.iter()).copied().collect();
        let keys = access_keys(&labels);
        let interactive: HashMap<NodeId, Interactive> = controls
            .iter()
            .zip(keys)
            .map(|((role, c), key)| {
                let radius = match role {
                    Role::Switch(_) => radius::SM,
                    Role::Card(_) => radius::LG,
                };
                let mut what = Interactive {
                    access_key: key,
                    radius,
                    ..Interactive::default()
                };
                if let Role::Card(i) = *role {
                    page.interact(i, &mut what);
                }
                (c.node, what)
            })
            .collect();

        // The header's texts and switches, and the cards: named by what
        // they show, a card's sentence its description. A card the keyboard
        // passes by does nothing when invoked (it answers the pointer
        // alone): a group, not a button.
        let cards = kit.cards.take();
        let sentence = |title: &str| {
            cards
                .iter()
                .find(|(t, _)| t == title)
                .map(|(_, about)| about.clone())
                .unwrap_or_default()
        };
        let mut access = vec![
            Access::new(title, AccessRole::Text, which.title()),
            Access::new(about, AccessRole::Text, which.about()),
            Access::new(note, AccessRole::Text, note_text),
        ];
        for (&node, name) in switches.iter().zip(names) {
            access.push(Access::new(node, AccessRole::Button, name));
        }
        for (role, c) in &controls {
            if let Role::Card(i) = *role {
                let title = titles.get(i).copied().unwrap_or_default();
                let role = if interactive.get(&c.node).is_some_and(|w| w.focusable) {
                    AccessRole::Button
                } else {
                    AccessRole::Group
                };
                access.push(Access {
                    description: sentence(title),
                    ..Access::new(c.node, role, title)
                });
            }
        }
        // The Icons page's cards take no input: groups.
        if let Page::Icons(p, _) = &page {
            for (node, (title, about)) in p.cards().into_iter().zip(&cards) {
                access.push(Access {
                    description: about.clone(),
                    ..Access::new(node, AccessRole::Group, title.clone())
                });
            }
        }

        *inner.shown.borrow_mut() = Some(Shown {
            tree,
            scene,
            scale: kit.scale,
            drawn,
            switches,
            page,
            controls,
            interactive,
            note: note_text,
            access,
            counter,
            cx,
            layer,
            _plates: vec![switch_plates, card_plates],
        });
        inner.built_reduced.set(motion.reduced());
        inner.built_glass.set(glass_state);
        self.hook_disclosures();
        self.map()?;
        // What the first layout asked for (a virtual list's first rows)
        // shows with the page.
        self.run_jobs()?;
        if let Some(role) = focused {
            let node = self.node(role);
            inner.window.focus(node, None);
        }
        // What the pointer and the keyboard hold now, shown at once.
        for node in [inner.window.hovered(), inner.window.pressed()]
            .into_iter()
            .flatten()
        {
            if let Some(c) = self.control(node) {
                if inner.window.hovered() == Some(node) {
                    c.hover(true, false)?;
                }
                if inner.window.pressed() == Some(node) {
                    c.press(true, false, motion)?;
                }
            }
        }
        // A title bar shows the window as it is.
        let frame = Event::Frame {
            maximized: inner.window.maximized(),
            active: inner.window.active(),
        };
        self.input(&frame)?;
        self.count_from(before);
        Ok(())
    }

    /// Gives the window what takes input where the layout put it. (While
    /// the page is being changed, the change gives it.)
    fn map(&self) -> Result<()> {
        let map = {
            let Ok(shown) = self.0.shown.try_borrow() else {
                return Ok(());
            };
            let Some(shown) = shown.as_ref() else {
                return Ok(());
            };
            let mut interactive = shown.interactive.clone();
            if let Some(page) = shown.page.widgets() {
                page.interactive(&mut interactive);
            }
            // With something open over the page, only it takes input.
            let takes = shown.layer.takes(&shown.tree);
            interactive.retain(|&n, _| takes(n));
            Map::new(&shown.tree, &interactive)
        };
        self.0.window.set_targets(map);
        Ok(())
    }

    /// Widgets asked to change the tree (a list scrolled, a menu opened):
    /// it is changed and laid out again, then what waited for that runs.
    /// What the new layout asked for in turn (a virtual list's rows where
    /// it scrolled to) runs before the thread is given back, so it shows in
    /// the same frame.
    fn run_jobs(&self) -> Result<()> {
        let Some(cx) = self.0.shown.borrow().as_ref().map(|s| Rc::clone(&s.cx)) else {
            return Ok(());
        };
        if !cx.waiting() {
            return Ok(());
        }
        for _ in 0..JOB_ROUNDS {
            let jobs = cx.take_jobs();
            if jobs.is_empty() {
                break;
            }
            {
                let mut shown = self.0.shown.borrow_mut();
                let Some(shown) = shown.as_mut() else {
                    return Ok(());
                };
                let Shown { tree, scene, .. } = shown;
                for job in jobs {
                    job.run(tree, scene)?;
                }
            }
            self.relayout()?;
        }
        cx.laid_out();
        self.count();
        Ok(())
    }

    /// A disclosure's title was invoked: it shows or hides what it holds,
    /// and the page is laid out again.
    fn hook_disclosures(&self) {
        let page = match self.0.shown.borrow().as_ref().map(|s| &s.page) {
            Some(page) => match page.widgets() {
                Some(p) => p.clone(),
                None => return,
            },
            None => return,
        };
        for i in 0..page.disclosures() {
            let Some(d) = page.disclosure(i) else {
                continue;
            };
            let me = Rc::downgrade(&self.0);
            d.on_toggle(move |on| {
                if let Some(inner) = me.upgrade() {
                    let _ = Gallery(inner).expand(i, on);
                }
            });
        }
    }

    fn expand(&self, i: usize, on: bool) -> Result<()> {
        {
            let mut shown = self.0.shown.borrow_mut();
            let Some(shown) = shown.as_mut() else {
                return Ok(());
            };
            let Some(page) = shown.page.widgets() else {
                return Ok(());
            };
            let Some(d) = page.disclosure(i) else {
                return Ok(());
            };
            d.set_expanded(&mut shown.tree, on)?;
        }
        self.relayout()?;
        self.count();
        Ok(())
    }

    /// On a widgets' page, what its live widgets on show are to assistive
    /// technology, each with where it is (DIPs). What is out of the tree (a
    /// collapsed disclosure's panel, a wizard's other steps) is not on show.
    pub fn access(&self) -> Vec<(Access, Rect)> {
        let shown = self.0.shown.borrow();
        let Some(shown) = shown.as_ref() else {
            return Vec::new();
        };
        let Some(page) = shown.page.widgets() else {
            return Vec::new();
        };
        page.access()
            .into_iter()
            .filter(|a| shown.tree.attached(a.node))
            .map(|a| {
                let r = shown.tree.absolute(a.node);
                (a, r)
            })
            .collect()
    }

    /// What the window shows, to assistive technology: the header, the
    /// cards or the live widgets and the labels; none while the page is
    /// being changed.
    pub fn snapshot(&self) -> Option<Snapshot> {
        let shown = self.0.shown.try_borrow().ok()?;
        let shown = shown.as_ref()?;
        let mut entries = shown.access.clone();
        entries.push(Access::new(
            shown.counter,
            AccessRole::Text,
            self.0.counter.reading.borrow().clone(),
        ));
        if let Some(page) = shown.page.widgets() {
            entries.extend(page.access());
            entries.extend(page.labels());
        }
        // What a closed popup holds is not shown.
        entries.retain(|a| shown.layer.shows(&shown.tree, a.node));
        let words = Words {
            switch: tr("toggle switch").to_owned(),
            alert: tr("alert").to_owned(),
            status: tr("status").to_owned(),
        };
        Some(Snapshot::new(&shown.tree, entries).with_words(words))
    }

    /// Where the inactive components on show are (DIPs): the disabled
    /// controls and the pictures of one. WCAG 1.4.3 asks no contrast of
    /// their text.
    pub fn inactive(&self) -> Vec<Rect> {
        let mut out: Vec<Rect> = self
            .snapshot()
            .map(|s| {
                s.elements
                    .iter()
                    .filter(|e| !e.access.enabled)
                    .map(|e| e.visible())
                    .collect()
            })
            .unwrap_or_default();
        if let Some(shown) = self.0.shown.borrow().as_ref() {
            if let Some(page) = shown.page.widgets() {
                out.extend(page.inactive().iter().map(|&n| shown.tree.absolute(n)));
            }
        }
        out
    }

    /// On a widgets' page, where the tooltip on show is (DIPs).
    pub fn tooltip(&self) -> Option<Rect> {
        self.0
            .shown
            .borrow()
            .as_ref()?
            .page
            .widgets()?
            .tips()?
            .frame()
    }

    /// The node that plays `role` now.
    fn node(&self, role: Role) -> Option<NodeId> {
        let shown = self.0.shown.borrow();
        let shown = shown.as_ref()?;
        shown
            .controls
            .iter()
            .find(|&&(r, _)| r == role)
            .map(|(_, c)| c.node)
    }

    /// The window's size or scale changed.
    fn relayout(&self) -> Result<()> {
        let inner = &self.0;
        let scale = inner.window.scale();
        let rebuild = inner
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|s| s.scale != scale);
        if rebuild {
            // The plates under the page's moving parts are drawn for one
            // scale.
            return self.build();
        }
        let before = inner.ui.surfaces().redraws();
        {
            let mut shown = inner.shown.borrow_mut();
            let Some(shown) = shown.as_mut() else {
                return Ok(());
            };
            let (w, h) = inner.window.size();
            let direction = if inner.arabic.get() {
                Direction::Rtl
            } else {
                Direction::Ltr
            };
            shown.tree.layout(Size::new(w, h), scale, direction);
            shown.scene.apply(&mut shown.tree)?;
            for d in &shown.drawn {
                let r = shown.tree.frame(d.node);
                d.drawing.resize_at(scale, (r.w, r.h))?;
            }
            shown.page.place(&shown.tree)?;
            for (_, c) in &shown.controls {
                c.centre(&shown.tree)?;
            }
        }
        self.map()?;
        self.count_from(before);
        Ok(())
    }

    /// Something started or ended, or reduced motion changed.
    fn motion_changed(&self) {
        self.count();
        let inner = &self.0;
        if inner.ui.motion().reduced() != inner.built_reduced.get() {
            // Windows' setting changed: built again with the note that says
            // so, out of whatever is running now.
            let me = Rc::downgrade(&self.0);
            let _ = inner.ui.after(Duration::from_millis(1), move || {
                if let Some(inner) = me.upgrade() {
                    if inner.ui.motion().reduced() != inner.built_reduced.get() {
                        let _ = Gallery(inner).build();
                    }
                }
            });
        }
    }

    /// How glass is drawn now; from the first call on, a change builds the
    /// Glass page again with the note that says so.
    fn glass_state(&self) -> Result<GlassState> {
        let inner = &self.0;
        let glass = inner.ui.glass()?;
        if !inner.glass_watched.replace(true) {
            let me = Rc::downgrade(&self.0);
            glass.watch(move || {
                let Some(inner) = me.upgrade() else {
                    return;
                };
                let me = Rc::downgrade(&inner);
                let _ = inner.ui.after(Duration::from_millis(1), move || {
                    if let Some(inner) = me.upgrade() {
                        let now = inner.ui.glass_made().map(|g| g.state());
                        if inner.which.get() == Which::Glass && now != inner.built_glass.get() {
                            let _ = Gallery(inner).build();
                        }
                    }
                });
            });
        }
        Ok(glass.state())
    }

    /// Reads the counter soon, unless it is read already.
    fn count(&self) {
        let ui = &self.0.ui;
        self.count_from(ui.surfaces().redraws());
    }

    /// As [`Gallery::count`], with the paints since `redraws` counted.
    fn count_from(&self, redraws: u64) {
        let counter = &self.0.counter;
        if counter.ticking.replace(true) {
            return;
        }
        counter.since.set((redraws, self.0.ui.motion().started()));
        counter.quarters.borrow_mut().clear();
        // The first reading as soon as what set it off is done.
        self.tick_later(Duration::from_millis(1));
    }

    fn tick_later(&self, delay: Duration) {
        let me = Rc::downgrade(&self.0);
        let _ = self.0.ui.after(delay, move || {
            if let Some(inner) = me.upgrade() {
                Gallery(inner).tick();
            }
        });
    }

    fn tick(&self) {
        let inner = &self.0;
        let counter = &inner.counter;
        let (redraws, started) = counter.since.get();
        let added = (
            inner.ui.surfaces().redraws().saturating_sub(redraws),
            inner.ui.motion().started().saturating_sub(started),
        );
        let (drawn, begun) = {
            let mut quarters = counter.quarters.borrow_mut();
            quarters.push_back(added);
            if quarters.len() > QUARTERS {
                quarters.pop_front();
            }
            quarters
                .iter()
                .fold((0, 0), |(d, b), &(dq, bq)| (d + dq, b + bq))
        };
        counter.numbers.set((drawn, begun));
        let now = reading(drawn, begun);
        if *counter.reading.borrow() != now {
            *counter.reading.borrow_mut() = now;
            if let Some(surface) = counter.surface.borrow().as_ref() {
                let _ = surface.paint();
            }
        }
        // Its own paint is not counted.
        counter
            .since
            .set((inner.ui.surfaces().redraws(), inner.ui.motion().started()));
        if drawn > 0 || begun > 0 || inner.ui.motion().running() > 0 {
            self.tick_later(QUARTER);
        } else {
            counter.ticking.set(false);
        }
    }
}

fn reading(redraws: u64, animations: u64) -> String {
    trf("Redraws: {}/s · Animations: {}/s", &[&redraws, &animations])
}

/// The page switch: which page is on show.
fn page_name(which: Which) -> &'static str {
    match which {
        Which::Motion => tr("Page: Motion"),
        Which::Glass => tr("Page: Glass"),
        Which::Icons => tr("Page: Icons"),
        Which::Micro => tr("Page: Micro"),
        Which::Buttons => tr("Page: Buttons"),
        Which::Choices => tr("Page: Choices"),
        Which::Segments => tr("Page: Segments"),
        Which::Values => tr("Page: Values"),
        Which::Progress => tr("Page: Progress"),
        Which::Labels => tr("Page: Labels"),
        Which::Settings => tr("Page: Settings"),
        Which::Messages => tr("Page: Messages"),
        Which::Fields => tr("Page: Fields"),
        Which::Lists => tr("Page: Lists"),
        Which::Dialogs => tr("Page: Dialogs"),
        Which::Long => tr("Page: Long lists"),
        Which::Colours => tr("Page: Colours"),
        Which::Shortcuts => tr("Page: Shortcuts"),
        Which::Preview => tr("Page: Preview"),
        Which::Charts => tr("Page: Charts"),
        Which::Sidebar => tr("Page: Sidebar"),
        Which::TitleBar => tr("Page: Title bar"),
        Which::Wizard => tr("Page: Wizard"),
    }
}

fn motion_name(motion: &Motion) -> &'static str {
    match motion.forced() {
        None => tr("Motion as in Windows"),
        Some(true) => tr("Reduced motion"),
        Some(false) => tr("Full motion"),
    }
}

/// How glass is drawn, in a sentence.
fn glass_note(state: GlassState) -> &'static str {
    match state {
        GlassState::Glass => {
            tr("Windows' transparency effects are on: each glass plate blurs what is behind it.")
        }
        GlassState::Fallback => tr(
            "Windows' transparency effects are off, so each glass material is its tint, nearly opaque.",
        ),
        GlassState::HighContrast => tr("High contrast is on: system colours and no glass."),
    }
}

/// What the motion follows, in a sentence.
fn note_text(motion: &Motion) -> &'static str {
    match motion.forced() {
        None if motion.windows_reduced() => {
            tr("Windows' animation effects are off, so every movement is a short fade.")
        }
        None => tr("Windows' animation effects are on."),
        Some(true) => tr("Reduced motion: every movement is a short fade."),
        Some(false) => tr("Full motion, whatever Windows says."),
    }
}

/// A node drawn into a surface of its size.
pub(crate) struct Drawn {
    pub node: NodeId,
    pub surface: Surface,
    pub drawing: Drawing,
    pub sprite: SpriteVisual,
}

/// What a page is built with.
pub(crate) struct Kit {
    pub ui: Rc<Ui>,
    pub text: Rc<Text>,
    pub theme: Theme,
    pub direction: Direction,
    pub scale: f32,
    /// The title and the sentence of each card made, for assistive
    /// technology.
    pub cards: RefCell<Vec<(String, String)>>,
}

impl Kit {
    pub fn rtl(&self) -> bool {
        self.direction == Direction::Rtl
    }

    pub fn para(&self) -> Para {
        Para::new(self.direction)
    }

    pub fn motion(&self) -> &Rc<Motion> {
        self.ui.motion()
    }

    /// A node as big as `text` in `style`.
    fn label(&self, tree: &mut Tree, text: &str, style: Style) -> NodeId {
        tree.add(
            Kind::Leaf(self.text.leaf(text, style, self.para())),
            Props::default(),
        )
    }

    /// A switch in the header showing `name`.
    fn switch(&self, tree: &mut Tree, name: &str) -> NodeId {
        let text = Rc::clone(&self.text);
        let name = name.to_owned();
        let para = self.para().single_line();
        tree.add(
            Kind::Leaf(Leaf::Measured(Rc::new(move |_| {
                let size = text
                    .measure(&name, Style::BODY, para, f32::INFINITY)
                    .unwrap_or(Size::ZERO);
                Size::new(size.w.ceil() + 2.0 * SWITCH_PADDING, SWITCH_HEIGHT)
            }))),
            Props::default(),
        )
    }

    fn switch_paint(&self, name: &str) -> Paint {
        let text = Rc::clone(&self.text);
        let name = name.to_owned();
        let (theme, para) = (self.theme, self.para().single_line());
        Box::new(move |dc, size| {
            let layout = text.layout(&name, Style::BODY, para, f32::INFINITY)?;
            let s = layout.size();
            layout.draw(
                dc,
                (size.Width - s.w) / 2.0,
                (size.Height - s.h) / 2.0,
                TEXT_PRIMARY.get(theme),
            )
        })
    }

    /// Paints a label's `text` in `style`, from its start edge.
    fn text(&self, text: &str, style: Style, colour: Token) -> Paint {
        let fonts = Rc::clone(&self.text);
        let text = text.to_owned();
        let (para, colour, rtl) = (self.para(), colour.get(self.theme), self.rtl());
        Box::new(move |dc, size| {
            // Broken where it was measured, though snapping may have made
            // its frame a pixel narrower.
            let measured = fonts.layout(&text, style, para, f32::INFINITY)?.size().w;
            let width = draw_width(measured, size.Width, 1.0 / pixel(dc));
            let x = if rtl { size.Width - width } else { 0.0 };
            fonts
                .layout(&text, style, para, width)?
                .draw(dc, x, 0.0, colour)
        })
    }

    /// Shows `node` drawn by `paint`, at the size the layout gave it: in a
    /// visual the scene puts at its frame, which the drawing's text may
    /// reach past (see `Drawing`). Over the drawing, what a page puts in
    /// that visual.
    pub fn draw(
        &self,
        tree: &Tree,
        scene: &mut Scene,
        node: NodeId,
        paint: Paint,
    ) -> Result<Drawn> {
        let r = tree.frame(node);
        let sprite = self.ui.compositor().CreateSpriteVisual()?;
        let drawing = Drawing::on(&self.ui, self.scale, &sprite.cast()?, (r.w, r.h), paint)?;
        scene.show(tree, node, &sprite.cast()?)?;
        Ok(Drawn {
            node,
            surface: drawing.surface().clone(),
            drawing,
            sprite,
        })
    }

    /// A brush drawing a rounded plate at any size: drawn once, its corners
    /// kept and its middle stretched.
    pub fn plate(
        &self,
        corner: f32,
        fill: Color,
        line: Option<Color>,
    ) -> Result<(Surface, CompositionNineGridBrush)> {
        self.nine(corner, move |dc, r| plate(dc, r, corner, fill, line))
    }

    /// The plates of elements that take input, filled with `fill`: at rest
    /// edged with `line.subtle`; hovered, 3 % more white and edged with
    /// `line.strong` (`02` §5).
    pub fn plates(&self, corner: f32, fill: Token) -> Result<Plates> {
        let (fill, theme) = (fill.get(self.theme), self.theme);
        let (rest_surface, rest) = self.plate(corner, fill, Some(LINE_SUBTLE.get(theme)))?;
        let (hover_surface, hover) = self.nine(corner, move |dc, r| {
            plate(dc, r, corner, fill, None)?;
            plate(
                dc,
                r,
                corner,
                HOVER_LIFT.get(theme),
                Some(LINE_STRONG.get(theme)),
            )
        })?;
        Ok(Plates {
            rest,
            hover,
            _surfaces: [rest_surface, hover_surface],
        })
    }

    /// Shows `node` as an element that takes input: `plates` under its
    /// content, drawn by `paint` at the size the layout gave it.
    pub fn control(
        &self,
        tree: &Tree,
        scene: &mut Scene,
        node: NodeId,
        paint: Paint,
        plates: &Plates,
    ) -> Result<(Drawn, Control)> {
        let c = self.ui.compositor();
        let holder = c.CreateContainerVisual()?;
        let whole = Vector2 { X: 1.0, Y: 1.0 };
        let layer = |brush: &CompositionNineGridBrush| -> Result<SpriteVisual> {
            let sprite = c.CreateSpriteVisual()?;
            sprite.SetBrush(brush)?;
            sprite.SetRelativeSizeAdjustment(whole)?;
            holder.Children()?.InsertAtTop(&sprite)?;
            Ok(sprite)
        };
        layer(&plates.rest)?;
        let hover = layer(&plates.hover)?;
        hover.SetOpacity(0.0)?;
        let r = tree.frame(node);
        // What it shows, and what a page puts over that.
        let sprite = c.CreateSpriteVisual()?;
        sprite.SetRelativeSizeAdjustment(whole)?;
        holder.Children()?.InsertAtTop(&sprite)?;
        let drawing = Drawing::on(&self.ui, self.scale, &sprite.cast()?, (r.w, r.h), paint)?;
        scene.show(tree, node, &holder)?;
        let control = Control {
            node,
            hover: Animated::new(self.motion(), &hover.cast()?)?,
            press: Animated::new(self.motion(), &holder.cast()?)?,
            holder,
        };
        control.centre(tree)?;
        Ok((
            Drawn {
                node,
                surface: drawing.surface().clone(),
                drawing,
                sprite,
            },
            control,
        ))
    }

    /// A brush drawing what `paint` draws in a rectangle (a plate with
    /// corners `corner`) at any size: drawn once, its corners kept and its
    /// middle stretched.
    fn nine(
        &self,
        corner: f32,
        paint: impl Fn(&ID2D1DeviceContext, D2D_RECT_F) -> Result<()> + 'static,
    ) -> Result<(Surface, CompositionNineGridBrush)> {
        let side = 2.0 * corner + 2.0;
        let surface = self.ui.surfaces().create(
            WinSize {
                Width: side,
                Height: side,
            },
            self.scale,
            Box::new(move |dc, size| paint(dc, full(size))),
        )?;
        // Stretched to the sprite's shape, not kept square.
        surface.brush().SetStretch(CompositionStretch::Fill)?;
        let brush = self.ui.compositor().CreateNineGridBrush()?;
        brush.SetSource(surface.brush())?;
        // The corners in the surface's pixels, shown at their size in DIPs.
        brush.SetInsets(corner * self.scale)?;
        brush.SetInsetScales(1.0 / self.scale)?;
        Ok((surface, brush))
    }

    /// A card: its plate, its title and what it is about; `rest` draws what
    /// else it shows.
    pub fn card(
        &self,
        title: &str,
        about: &str,
        rest: impl Fn(&ID2D1DeviceContext, WinSize) -> Result<()> + 'static,
    ) -> Paint {
        self.cards
            .borrow_mut()
            .push((title.to_owned(), about.to_owned()));
        let text = Rc::clone(&self.text);
        let (title, about) = (title.to_owned(), about.to_owned());
        let (theme, para) = (self.theme, self.para());
        Box::new(move |dc, size| {
            let pad = space::CARD_PADDING;
            let width = size.Width - 2.0 * pad;
            text.layout(&title, Style::TITLE, para.single_line(), width)?
                .draw(dc, pad, pad, TEXT_PRIMARY.get(theme))?;
            text.layout(&about, Style::CAPTION, para.max_lines(2), width)?
                .draw(dc, pad, motion::ABOUT_TOP, TEXT_SECONDARY.get(theme))?;
            rest(dc, size)
        })
    }
}

/// The plates of one look of element: at rest and hovered.
pub(crate) struct Plates {
    rest: CompositionNineGridBrush,
    hover: CompositionNineGridBrush,
    _surfaces: [Surface; 2],
}

/// An element that takes input: its plate at rest, its hover plate over
/// that, its content on top; the whole shrinks about its middle when
/// pressed.
#[derive(Clone)]
pub(crate) struct Control {
    pub node: NodeId,
    holder: ContainerVisual,
    hover: Animated,
    press: Animated,
}

impl Control {
    /// Hovered or not; `animate`: with `m.snap`, whose period is the 120 ms
    /// of `02` §5.
    fn hover(&self, on: bool, animate: bool) -> Result<()> {
        self.hover
            .opacity(if on { 1.0 } else { 0.0 }, animate.then_some(SNAP))
    }

    /// Pressed or not: it shrinks with `m.snap`; with reduced motion at
    /// once, without moving.
    fn press(&self, on: bool, animate: bool, motion: &Motion) -> Result<()> {
        let s = if on { PRESS_SCALE } else { 1.0 };
        let spring = (animate && !motion.reduced()).then_some(SNAP);
        self.press.scale(Vector3 { X: s, Y: s, Z: 1.0 }, spring)
    }

    /// Shrinks about its middle.
    fn centre(&self, tree: &Tree) -> Result<()> {
        let r = tree.frame(self.node);
        self.holder.SetCenterPoint(Vector3 {
            X: r.w / 2.0,
            Y: r.h / 2.0,
            Z: 0.0,
        })
    }
}

/// The whole of a surface of `size`.
pub(crate) fn full(size: WinSize) -> D2D_RECT_F {
    rect(0.0, 0.0, size.Width, size.Height)
}

pub(crate) fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// `v` DIPs on the nearest physical pixel, at `scale` pixels a DIP: a
/// stroke drawn from there is not smeared over two pixels.
pub(crate) fn snap(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}

/// `text` with the space after each number a no-break space, so that a
/// number never ends a line apart from its unit ("6 DIP", "3 مرات").
pub(crate) fn keep_numbers(text: &str) -> String {
    let mut last = ' ';
    text.chars()
        .map(|c| {
            let out = if c == ' ' && last.is_ascii_digit() {
                '\u{a0}'
            } else {
                c
            };
            last = c;
            out
        })
        .collect()
}

/// `text` with the spaces of its last sentence no-break spaces, so that a
/// wrapped line never parts a short closing sentence ("This can't be
/// undone.").
pub(crate) fn keep_last_sentence(text: &str) -> String {
    let start = text.rfind(". ").map_or(0, |i| i + 2);
    format!("{}{}", &text[..start], text[start..].replace(' ', "\u{a0}"))
}

/// `text` with its last space a no-break space, so that a wrapped line
/// never leaves one word alone under it. A text of three words or fewer
/// stays as it is.
pub(crate) fn keep_last_words(text: &str) -> String {
    match text.rfind(' ') {
        Some(i) if text.matches(' ').count() >= 3 => {
            format!("{}\u{a0}{}", &text[..i], &text[i + 1..])
        }
        _ => text.to_owned(),
    }
}

/// One physical pixel, in DIPs.
fn pixel(dc: &ID2D1DeviceContext) -> f32 {
    let (mut x, mut y) = (96.0, 96.0);
    // SAFETY: reads the context's DPI into the two values.
    unsafe { dc.GetDpi(&mut x, &mut y) };
    96.0 / x
}

/// A rounded rectangle filled with `fill`, edged with one pixel of `line`.
pub(crate) fn plate(
    dc: &ID2D1DeviceContext,
    r: D2D_RECT_F,
    corner: f32,
    fill: Color,
    line: Option<Color>,
) -> Result<()> {
    let rounded = |r: D2D_RECT_F, c: f32| D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: c,
        radiusY: c,
    };
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&d2d(fill), None)?;
        dc.FillRoundedRectangle(&rounded(r, corner), &brush);
        if let Some(line) = line {
            let px = pixel(dc);
            let i = px / 2.0;
            let edge = D2D_RECT_F {
                left: r.left + i,
                top: r.top + i,
                right: r.right - i,
                bottom: r.bottom - i,
            };
            let brush = dc.CreateSolidColorBrush(&d2d(line), None)?;
            dc.DrawRoundedRectangle(&rounded(edge, corner - i), &brush, px, None);
        }
    }
    Ok(())
}

/// A line through `points`, `width` DIPs wide (one pixel when 0).
pub(crate) fn polyline(
    dc: &ID2D1DeviceContext,
    points: &[Vector2],
    colour: Color,
    width: f32,
) -> Result<()> {
    let Some((first, rest)) = points.split_first() else {
        return Ok(());
    };
    let width = if width > 0.0 { width } else { pixel(dc) };
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw; the
    // sink is closed before the geometry is drawn.
    unsafe {
        let geometry = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        sink.BeginFigure(*first, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddLines(rest);
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
        dc.DrawGeometry(&geometry, &brush, width, None);
    }
    Ok(())
}
