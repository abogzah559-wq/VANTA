//! The settings window (`02` §8): 1120 × 740 at first, no smaller than
//! 920 × 600. The sidebar runs from the window's top at its start edge,
//! its header (the collapse button, the mark, "VANTA") on the row of
//! VANTA's own title bar, which holds the caption buttons; beside the
//! sidebar, past a hairline ([`Edge`]), under the bar, the chosen page
//! ([`Frame`]), one of [`pages::GROUPS`].
//!
//! Choosing a page: the page shown fades and leaves; the chosen one comes,
//! rising, while the sidebar's pill travels to it (`02` §8). The window
//! opens on Overview, then, within a run, on the page it last showed, with
//! the sidebar as it was ([`Place`]).
//!
//! `Ctrl+K`, or the sidebar's search field, opens the command palette
//! over the whole window: it finds the options the pages added to the
//! index ([`Index`]) by their name in either language, and shows each by
//! the UI's, with its page. Choosing one shows its page, brings its row
//! into view, gives it the focus and flashes an `accent.soft` plate over
//! it ([`vanta_ui::micro::flash`]).
//!
//! The dot at the sidebar's foot says "Diagnostics" in a neutral tone
//! until something reports a state; choosing it shows the General page.
//!
//! Each page is a part of the view ([`View::part`]) made on its own: the
//! one shown with the window, the others soon after
//! ([`SettingsWindow::make_rest`]) or when they are chosen, and each made
//! again on its own when what it shows changed
//! ([`SettingsWindow::again`]): the window comes at once, and what a
//! thread found for one page neither redraws nor moves another.
//!
//! Closing the window hides it (`01` §4): the app destroys it later.
//!
//! The Overview reads only while it is seen: the window shown and not
//! minimized, its page chosen ([`Overview::set_watching`]).
//!
//! In development builds a page with nothing in it yet says so (`03`
//! F2.4): an empty state, "This page is under construction.", whose button
//! opens the Overview. No release is shipped before the pages exist.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::input::{Chord, Event, Key, Mods};
use vanta_ui::layout::{Align, Direction, Insets, Kind, NodeId, Props, Stack};
use vanta_ui::tokens::title_bar::HEIGHT;
use vanta_ui::tokens::{Theme, TEXT_PRIMARY};
use vanta_ui::ui::Ui;
use vanta_ui::view::{Build, Builder, View};
use vanta_ui::widgets::frame::{Card, EmptyState};
use vanta_ui::widgets::palette::{Entry, Palette};
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::sidebar::{self, Sidebar};
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::titlebar::{TitleBar, Words};
use vanta_ui::widgets::Widget;
use vanta_ui::window::{Window, WindowOptions};
use windows::core::{Error, Result};
use windows::Win32::Foundation::E_INVALIDARG;

use super::menu::{mark, words};
use super::options::{Index, Key as OptionKey};
use super::overview::Overview;
use super::page::{Edge, Frame};
use super::pages;
use super::tokens::{WINDOW, WINDOW_MIN};
use crate::i18n::{is_arabic, tr};

/// Where an option is: its page, its row, the scroll view that holds it,
/// and the control at the row's end that takes the focus when the row
/// is not one itself (a row's control takes the focus, not the row).
#[derive(Clone)]
pub struct Spot {
    pub page: usize,
    pub row: NodeId,
    pub scroll: Option<ScrollView>,
    pub control: Option<NodeId>,
}

/// Makes the options of the page being made into it ([`Frame::groups`])
/// and adds them to the index; it is called for each page.
pub type Content = Rc<dyn Fn(&mut Builder, &Making, &mut Index<Spot>) -> Result<()>>;

/// The page being made ([`Content`]): one page at a time.
pub struct Making<'a> {
    page: usize,
    frame: &'a Frame,
}

impl Making<'_> {
    /// Page `page`'s frame, when it is the one being made.
    pub fn get(&self, page: usize) -> Option<&Frame> {
        (page == self.page).then_some(self.frame)
    }
}

/// Where the window was, within a run: the page it showed (counted
/// across the groups) and whether the sidebar was collapsed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub page: usize,
    pub collapsed: bool,
}

/// The pages not shown are made this long after the window came (its first
/// frames are over) or the user last did something, and then this long
/// after each other (what waits for the thread goes between them).
const REST_AFTER: Duration = Duration::from_millis(300);
const REST_EACH: Duration = Duration::from_millis(30);
/// As many pages stay drawn as this, the one shown and the one left last:
/// what a page draws takes 5 MB or so, all of them more than the window may
/// have (`08` §1). The others are made anew, not drawn.
const DRAWN: usize = 2;

/// The palette's shortcut.
const PALETTE: u32 = 1;

/// The settings window (see the module). Cloning gives another handle to
/// the same one.
#[derive(Clone)]
pub struct SettingsWindow(Rc<Inner>);

struct Inner {
    window: Window,
    view: View,
    made: Rc<Made>,
    overview: Overview,
    content: Content,
    /// The rest of the pages is being made ([`SettingsWindow::make_rest`]).
    resting: Cell<bool>,
    /// The pages drawn, the one left the longest ago first ([`DRAWN`]).
    visited: RefCell<Vec<usize>>,
}

/// What a build made, kept for the window (made again with each build).
#[derive(Default)]
struct Made {
    /// The options of the pages made; those of a page to be made again
    /// stay, by name, until it is.
    index: RefCell<Index<Spot>>,
    /// The pages whose options the index has.
    known: RefCell<BTreeSet<usize>>,
    palette: RefCell<Option<Palette>>,
    sidebar: RefCell<Option<Sidebar>>,
    /// The pages made so far, counted across the groups.
    frames: RefCell<BTreeMap<usize, Frame>>,
    /// The empty states of pages with nothing in them (development
    /// builds).
    empties: RefCell<BTreeMap<usize, EmptyState>>,
    /// Where the page shown goes.
    stack: Cell<Option<NodeId>>,
    /// The page shown; the sidebar's collapse when there was none yet.
    place: Cell<Place>,
}

impl Made {
    fn place(&self) -> Place {
        let place = self.place.get();
        Place {
            collapsed: self
                .sidebar
                .borrow()
                .as_ref()
                .map_or(place.collapsed, Sidebar::collapsed),
            ..place
        }
    }
}

/// The options F2.2 gives the pages: none yet (the pages' items bring
/// them).
pub fn no_options() -> Content {
    Rc::new(|_, _, _| Ok(()))
}

impl SettingsWindow {
    /// The window, hidden, in `theme` and `direction`, at `position` (its
    /// top-left corner, physical pixels; where Windows puts it when none),
    /// on `place`'s page.
    pub fn new(
        ui: &Rc<Ui>,
        theme: Theme,
        direction: Direction,
        position: Option<(i32, i32)>,
        place: Place,
        content: Content,
    ) -> Result<Self> {
        Self::make(ui, theme, direction, position, place, content, None)
    }

    /// [`SettingsWindow::new`] drawn at `scale` whatever its screen's
    /// (tests: `02` §12's 85, 100 and 150 %).
    pub fn at_scale(
        ui: &Rc<Ui>,
        theme: Theme,
        direction: Direction,
        position: Option<(i32, i32)>,
        place: Place,
        content: Content,
        scale: f32,
    ) -> Result<Self> {
        Self::make(ui, theme, direction, position, place, content, Some(scale))
    }

    fn make(
        ui: &Rc<Ui>,
        theme: Theme,
        direction: Direction,
        position: Option<(i32, i32)>,
        place: Place,
        content: Content,
        scale: Option<f32>,
    ) -> Result<Self> {
        let window = Window::new(
            ui,
            &WindowOptions {
                title: "VANTA",
                size: WINDOW,
                position,
                theme,
                title_bar: Some(HEIGHT),
                hidden: true,
                scale,
                ..WindowOptions::default()
            },
        )?;
        window.set_min_size(Some(WINDOW_MIN));
        window.add_shortcut(Chord::new(Mods::CTRL, Key(u16::from(b'K'))), PALETTE);
        let made = Rc::new(Made::default());
        made.place.set(Place {
            page: place.page.min(pages::all().count() - 1),
            ..place
        });
        let overview = Overview::new();
        let build: Build = {
            let (made, overview) = (Rc::clone(&made), overview.clone());
            let content = Rc::clone(&content);
            Rc::new(move |b| build(b, &content, &made, &overview))
        };
        super::changed::fresh();
        super::apps::fresh();
        super::apps_editor::fresh();
        super::apps_suggest::fresh();
        super::tweaks::fresh();
        super::desktop::fresh();
        super::clean_desktop::fresh();
        super::apps_packs::fresh();
        let view = View::new(ui, &window, theme, direction, words(), build)?;
        let inner = Rc::new(Inner {
            window,
            view,
            made,
            overview,
            content,
            resting: Cell::new(false),
            visited: RefCell::default(),
        });
        let weak = Rc::downgrade(&inner);
        inner.window.on_seen(move |seen| {
            if let Some(inner) = weak.upgrade() {
                let me = SettingsWindow(inner);
                me.watch_if_seen();
                me.make_rest();
                // Closed, not minimized: an app's editor is done. (Told
                // before it is hidden, so not `visible`.)
                if !seen && !me.window().minimized() {
                    super::apps_editor::left();
                }
            }
        });
        // Each page is made again with what a thread found or a change
        // left, the rest of the window as it is.
        let weak = Rc::downgrade(&inner);
        inner.overview.on_rebuild(move || {
            if let Some(inner) = weak.upgrade() {
                SettingsWindow(inner).again("Overview");
            }
        });
        let weak = Rc::downgrade(&inner);
        super::apps::on_rebuild(move || {
            if let Some(inner) = weak.upgrade() {
                SettingsWindow(inner).again("Apps");
            }
        });
        let weak = Rc::downgrade(&inner);
        super::tweaks::on_rebuild(move || {
            if let Some(inner) = weak.upgrade() {
                SettingsWindow(inner).again("Tweaks");
            }
        });
        let weak = Rc::downgrade(&inner);
        super::desktop::on_rebuild(move || {
            if let Some(inner) = weak.upgrade() {
                SettingsWindow(inner).again("Desktop");
            }
        });
        let weak = Rc::downgrade(&inner);
        super::display::on_rebuild(move || {
            if let Some(inner) = weak.upgrade() {
                SettingsWindow(inner).again("Screen light and colour");
            }
        });
        // The Shortcuts page after a change, the focus back where it was.
        let weak = Rc::downgrade(&inner);
        super::shortcuts::on_rebuild(move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let window = inner.window.clone();
            if !SettingsWindow(inner).again("Shortcuts") {
                return;
            }
            if let Some(node) = super::shortcuts::focus_after() {
                window.focus(Some(node), None);
            }
        });
        let weak = Rc::downgrade(&inner);
        super::health::on_rebuild(move || {
            if let Some(inner) = weak.upgrade() {
                SettingsWindow(inner).again("Device health");
            }
        });
        // The score's rows lead to their cards.
        let weak = Rc::downgrade(&inner);
        super::health::on_reach(move |spot| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            if let Err(e) = SettingsWindow(inner).reach(spot) {
                crate::log::error("settings", &e);
            }
        });
        let weak = Rc::downgrade(&inner);
        super::alerts::on_rebuild(move || {
            if let Some(inner) = weak.upgrade() {
                SettingsWindow(inner).again("Alerts");
            }
        });
        // The clean desktop's switches are on two pages; the one a switch
        // was turned on shows it already.
        let weak = Rc::downgrade(&inner);
        super::clean_desktop::on_rebuild(move |other| {
            if let Some(inner) = weak.upgrade() {
                let me = SettingsWindow(inner);
                let shown = me.place().page;
                for title in ["Aesthetics", "Desktop"] {
                    if !other || pages::index_of(title) != Some(shown) {
                        me.again(title);
                    }
                }
            }
        });
        // "What VANTA changed", with what a thread found, the focus back
        // where the list was. What it undid may show on any page.
        let weak = Rc::downgrade(&inner);
        super::changed::on_rebuild(move |focus| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let window = inner.window.clone();
            let me = SettingsWindow(inner);
            if focus.is_some() {
                super::tweaks::read_again();
                super::apps::read_again();
                super::clean_desktop::fresh();
                me.drop_others();
            }
            if !me.again("General") {
                return;
            }
            if let Some(node) = focus.and_then(super::changed::undo_button) {
                window.focus(Some(node), None);
            }
        });
        super::apps_editor::listen(&inner.window);
        let weak = Rc::downgrade(&inner);
        inner.view.on_input(move |_, event| {
            let Some(me) = weak.upgrade() else {
                return Ok(());
            };
            if let Event::Shortcut(PALETTE) = event {
                SettingsWindow(me).open_palette()?;
            } else {
                super::apps_editor::input(event);
            }
            Ok(())
        });
        let me = Self(inner);
        me.wire();
        let weak = Rc::downgrade(&me.0);
        me.0.view.on_built(move |_| {
            if let Some(inner) = weak.upgrade() {
                let me = SettingsWindow(inner);
                me.wire();
                me.watch_if_seen();
            }
        });
        me.watch_if_seen();
        me.follow_background()?;
        Ok(me)
    }

    /// The window's background as the settings keep it (`07` P8).
    pub fn follow_background(&self) -> Result<()> {
        let window = &self.0.window;
        window.set_glass(self.0.view.ui(), super::appearance::background())
    }

    /// The Overview page's readings.
    pub fn overview(&self) -> &Overview {
        &self.0.overview
    }

    /// The Overview reads while it is seen, and only then; the Device
    /// health page reads its drives each time it comes into sight, and its
    /// temperatures while it is seen.
    fn watch_if_seen(&self) {
        let (shown, page) = (self.0.window.seen(), self.0.made.place.get().page);
        self.0
            .overview
            .set_watching(shown && page == pages::overview());
        let health = shown && pages::index_of("Device health") == Some(page);
        super::health::set_seen(health);
        let microphone = shown && pages::index_of("Microphone") == Some(page);
        super::microphone_meters::set_seen(microphone);
    }

    pub fn window(&self) -> &Window {
        &self.0.window
    }

    pub fn view(&self) -> &View {
        &self.0.view
    }

    pub fn palette(&self) -> Option<Palette> {
        self.0.made.palette.borrow().clone()
    }

    pub fn sidebar(&self) -> Option<Sidebar> {
        self.0.made.sidebar.borrow().clone()
    }

    /// Page `i`, counted across the groups, made if it is not yet.
    pub fn frame(&self, i: usize) -> Option<Frame> {
        if let Err(e) = self.ensure(i) {
            crate::log::error("settings", &e);
        }
        self.0.made.frames.borrow().get(&i).cloned()
    }

    /// The pages made so far, counted across the groups.
    pub fn made(&self) -> Vec<usize> {
        self.0.made.frames.borrow().keys().copied().collect()
    }

    /// Whether a page is still to be made or let go of (tests: both wait
    /// until the user does nothing).
    pub fn resting(&self) -> bool {
        self.0.resting.get()
    }

    /// Makes page `i` unless it is made.
    fn ensure(&self, i: usize) -> Result<()> {
        // Twice when the window was built again meanwhile.
        for _ in 0..2 {
            if self.0.made.frames.borrow().contains_key(&i) {
                break;
            }
            self.make_page(i)?;
        }
        Ok(())
    }

    /// Makes page `i`, again when it is made: the rest of the window stays
    /// as it is, the page scrolled as it was. False when that must wait.
    fn make_page(&self, i: usize) -> Result<bool> {
        let me = &self.0;
        let (content, made, overview) = (&me.content, &me.made, &me.overview);
        let now = me
            .view
            .part(i, |b| make_page(b, i, content, made, overview))?;
        if now {
            self.wire_page(i);
        }
        Ok(now)
    }

    /// The page titled `title` shows something else now: made again at
    /// once when it is the page shown, when it is next wanted otherwise.
    /// Whether it was made now.
    pub fn again(&self, title: &str) -> bool {
        let Some(i) = pages::index_of(title) else {
            return false;
        };
        if self.place().page != i {
            self.drop_page(i);
            self.make_rest();
            return false;
        }
        match self.make_page(i) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(e) => {
                crate::log::error("settings", &e);
                return false;
            }
        }
        // The window is being built: once it is.
        let (weak, title) = (Rc::downgrade(&self.0), title.to_owned());
        let later = self.0.view.ui().after(Duration::ZERO, move || {
            if let Some(inner) = weak.upgrade() {
                SettingsWindow(inner).again(&title);
            }
        });
        if let Err(e) = later {
            crate::log::error("settings", &e);
        }
        false
    }

    /// Lets page `i`, not the one shown, go until it is wanted.
    fn drop_page(&self, i: usize) {
        let made = &self.0.made;
        self.0.visited.borrow_mut().retain(|&p| p != i);
        if !made.frames.borrow().contains_key(&i) {
            return;
        }
        match self.0.view.drop_part(i) {
            Ok(true) => {
                made.frames.borrow_mut().remove(&i);
                made.empties.borrow_mut().remove(&i);
                if let Some(p) = pages::all().nth(i) {
                    super::conflicts::leave(p.title);
                }
            }
            // Being built, it is made anew.
            Ok(false) => {}
            Err(e) => crate::log::error("settings", &e),
        }
    }

    /// Lets every page but the one shown go until it is wanted: what they
    /// show may be otherwise now.
    fn drop_others(&self) {
        let shown = self.place().page;
        for i in self.made() {
            if i != shown {
                self.drop_page(i);
            }
        }
        self.make_rest();
    }

    /// Makes the pages that are not made, one at a time while the window
    /// is seen and the user does nothing: going to one then finds it made.
    fn make_rest(&self) {
        if self.0.resting.replace(true) {
            return;
        }
        self.rest_after(REST_AFTER);
    }

    fn rest_after(&self, pause: Duration) {
        let weak = Rc::downgrade(&self.0);
        let next = self.0.view.ui().after(pause, move || {
            if let Some(inner) = weak.upgrade() {
                SettingsWindow(inner).rest();
            }
        });
        if let Err(e) = next {
            self.0.resting.set(false);
            crate::log::error("settings", &e);
        }
    }

    /// One step of [`SettingsWindow::make_rest`].
    fn rest(&self) {
        let made = &self.0.made;
        if !self.0.window.seen() {
            // Again when it is seen.
            self.0.resting.set(false);
            return;
        }
        let busy = self.0.view.ui().input_waits() || self.palette().is_some_and(|p| p.is_open());
        if busy {
            self.rest_after(REST_AFTER);
            return;
        }
        // What was left the longest ago goes first.
        let left = {
            let mut visited = self.0.visited.borrow_mut();
            (visited.len() > DRAWN).then(|| visited.remove(0))
        };
        if let Some(i) = left {
            self.drop_page(i);
            if let Err(e) = self.0.view.ui().device().trim() {
                crate::log::error("settings", &e);
            }
        }
        let next = (0..pages::all().count()).find(|i| !made.frames.borrow().contains_key(i));
        let Some(i) = next else {
            self.0.resting.set(false);
            return;
        };
        match self.make_page(i) {
            Ok(_) => self.rest_after(REST_EACH),
            Err(e) => {
                self.0.resting.set(false);
                crate::log::error("settings", &e);
            }
        }
    }

    /// The page it shows and the sidebar's state.
    pub fn place(&self) -> Place {
        self.0.made.place()
    }

    /// Runs `f` with every page's options (a page not made in this window
    /// yet is made).
    pub fn with_index<R>(&self, f: impl FnOnce(&Index<Spot>) -> R) -> R {
        for i in 0..pages::all().count() {
            if !self.0.made.known.borrow().contains(&i) {
                if let Err(e) = self.ensure(i) {
                    crate::log::error("settings", &e);
                }
            }
        }
        f(&self.0.made.index.borrow())
    }

    /// The place in the index of the option named `en` on the page titled
    /// `page_en` (English), its page made if it is not yet.
    pub fn option(&self, en: &str, page_en: &str) -> Option<usize> {
        if let Some(i) = pages::index_of(page_en) {
            if let Err(e) = self.ensure(i) {
                crate::log::error("settings", &e);
            }
        }
        self.0.made.index.borrow().named(en, page_en)
    }

    /// Option `en` of page `page_en` is changed with `control` now (its row
    /// shows another one).
    pub fn aim(&self, en: &str, page_en: &str, control: NodeId) {
        let mut index = self.0.made.index.borrow_mut();
        if let Some(i) = index.named(en, page_en) {
            if let Some(s) = index.get_mut(i) {
                s.at.control = Some(control);
            }
        }
    }

    /// Built again for Windows' colours and the UI's language.
    pub fn restyle(&self, theme: Theme, direction: Direction) -> Result<()> {
        self.0.view.restyle(theme, direction, words())
    }

    /// Opens the palette, when it is not open.
    pub fn open_palette(&self) -> Result<()> {
        match self.palette() {
            Some(p) if !p.is_open() => p.open(&self.0.window),
            _ => Ok(()),
        }
    }

    /// Shows page `i` (counted across the groups): the page shown goes,
    /// `i` comes (`02` §8). The sidebar's choice is the caller's.
    pub fn show_page(&self, i: usize) -> Result<()> {
        let made = &self.0.made;
        let was = made.place.get().page;
        // The page shown too: one that could not be made again is tried
        // once more.
        self.ensure(i)?;
        if i == was {
            return Ok(());
        }
        let frames = made.frames.borrow().clone();
        let (Some(stack), Some(new)) = (made.stack.get(), frames.get(&i).cloned()) else {
            return Ok(());
        };
        let old = frames.get(&was).cloned();
        made.place.set(Place {
            page: i,
            ..made.place.get()
        });
        {
            let mut visited = self.0.visited.borrow_mut();
            visited.retain(|&p| p != i && p != was);
            visited.extend([was, i]);
        }
        self.make_rest();
        // The chosen page joins at once (drawn, the first time), then rises
        // from transparent; the one shown fades, then leaves unless it was
        // chosen again meanwhile.
        let node = new.node();
        self.0.view.change_tree(|tree| {
            if tree.contains(node) && tree.parent(node).is_none() {
                tree.append(stack, node);
            }
        })?;
        new.come()?;
        self.watch_if_seen();
        super::conflicts::turned();
        super::changed::look();
        // None: it could not be made again, there is nothing to take away.
        let (Some(cx), Some(old)) = (self.0.view.cx(), old) else {
            return Ok(());
        };
        let weak = Rc::downgrade(made);
        let context = Rc::downgrade(&cx);
        let gone = old.node();
        old.go(move || {
            let (Some(made), Some(cx)) = (weak.upgrade(), context.upgrade()) else {
                return;
            };
            if made.place.get().page == was {
                return;
            }
            cx.change_tree(move |tree| {
                // Not when it went meanwhile, to be made again.
                if tree.contains(gone) && tree.parent(gone).is_some() {
                    tree.detach(gone);
                }
            });
        })
    }

    /// The window's parts answer the user: the sidebar chooses pages and
    /// searches; the palette finds in the index and jumps to what is
    /// chosen.
    fn wire(&self) {
        for i in self.made() {
            self.wire_page(i);
        }
        // A conflict's Fix reaches the other option's row.
        let weak = Rc::downgrade(&self.0);
        let makes = Rc::downgrade(&self.0);
        let shows = Rc::downgrade(&self.0);
        super::conflicts::wire(
            move |page, name| {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let me = SettingsWindow(inner);
                if let Some(i) = me.option(name, page) {
                    if let Err(e) = me.jump(i) {
                        crate::log::error("settings", &e);
                    }
                }
            },
            move |page| {
                let made = makes.upgrade().zip(pages::index_of(page));
                if let Some((inner, i)) = made {
                    if let Err(e) = SettingsWindow(inner).ensure(i) {
                        crate::log::error("settings", &e);
                    }
                }
            },
            move || {
                let inner = shows.upgrade().filter(|i| i.window.visible())?;
                pages::all()
                    .nth(inner.made.place.get().page)
                    .map(|p| p.title)
            },
        );
        if let Some(bar) = self.sidebar() {
            let weak = Rc::downgrade(&self.0);
            bar.on_change(move |i| {
                if let Some(inner) = weak.upgrade() {
                    if let Err(e) = SettingsWindow(inner).show_page(i) {
                        crate::log::error("settings", &e);
                    }
                }
            });
            let weak = Rc::downgrade(&self.0);
            bar.on_search(move || {
                if let Some(inner) = weak.upgrade() {
                    if let Err(e) = SettingsWindow(inner).open_palette() {
                        crate::log::error("settings", &e);
                    }
                }
            });
            let weak = Rc::downgrade(&self.0);
            bar.on_status(move || {
                if let Some(inner) = weak.upgrade() {
                    if let Err(e) = SettingsWindow(inner).to_diagnostics() {
                        crate::log::error("settings", &e);
                    }
                }
            });
        }
        self.wire_palette();
        self.make_rest();
        // What this version brings, told over whatever page shows.
        if super::general_updates::tells() {
            if let Err(e) = self.ensure(pages::general()) {
                crate::log::error("settings", &e);
            }
        }
    }

    /// Page `i`, just made, answers the user: what it keeps over the
    /// window (a sheet, a dialog) opens in it when it is asked for.
    fn wire_page(&self, i: usize) {
        let window = &self.0.window;
        match pages::all().nth(i).map(|p| p.title) {
            Some("Apps") => {
                super::apps_editor::wire(window);
                super::apps_suggest::wire(window);
            }
            Some("Tweaks") => super::tweaks::wire(window),
            Some("Capture") => super::capture_inside::wire(window),
            Some("Microphone") => super::microphone_page::wire(window),
            Some(page @ ("Overlay" | "Island")) => super::theme_crop::wire(page, window),
            Some("General") => {
                super::general_look::wire(window);
                super::general_updates::wire(window);
                super::general_backup::wire(window);
                super::self_test::wire(window);
                super::general_about::wire(window);
            }
            _ => {}
        }
        if let Some(state) = self.0.made.empties.borrow().get(&i) {
            let weak = Rc::downgrade(&self.0);
            state.action().on_invoke(move || {
                if let Some(inner) = weak.upgrade() {
                    SettingsWindow(inner).leave_for_overview();
                }
            });
        }
    }

    /// An empty page's button: the Overview chosen, and the focus, which
    /// was on the button, on the Overview's item in the sidebar (the button
    /// goes with its page), the ring as it was.
    fn leave_for_overview(&self) {
        let had = self.0.window.focused().is_some();
        if let Err(e) = self.choose(pages::overview()) {
            crate::log::error("settings", &e);
        }
        let item = self
            .sidebar()
            .and_then(|bar| bar.items().get(pages::overview()).copied());
        if let (true, Some(item)) = (had, item) {
            self.0.window.focus(Some(item), None);
        }
    }

    /// Page `i` chosen as the user would: in the sidebar too.
    pub fn choose(&self, i: usize) -> Result<()> {
        if let Some(bar) = self.sidebar() {
            bar.select(i)?;
        }
        self.show_page(i)
    }

    fn wire_palette(&self) {
        let Some(palette) = self.palette() else {
            return;
        };
        let weak = Rc::downgrade(&self.0);
        let found: Rc<RefCell<Vec<OptionKey>>> = Rc::default();
        let shown = Rc::clone(&found);
        palette.on_find(move |typed| {
            let Some(inner) = weak.upgrade() else {
                return Vec::new();
            };
            SettingsWindow(inner).with_index(|index| {
                let hits = index.find(typed);
                let arabic = is_arabic();
                let entries = hits
                    .iter()
                    .filter_map(|&i| index.get(i))
                    .map(|s| Entry {
                        title: if arabic { s.ar.clone() } else { s.en.clone() },
                        // Its page as the sidebar names it.
                        detail: pages::all()
                            .nth(s.at.page)
                            .map_or_else(String::new, |p| tr(p.title).to_owned()),
                    })
                    .collect();
                *shown.borrow_mut() = hits.iter().filter_map(|&i| index.key(i)).collect();
                entries
            })
        });
        let weak = Rc::downgrade(&self.0);
        palette.on_pick(move |i| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let me = SettingsWindow(inner);
            let at = {
                let index = me.0.made.index.borrow();
                found.borrow().get(i).and_then(|key| index.of(key))
            };
            if let Some(at) = at {
                if let Err(e) = me.jump(at) {
                    crate::log::error("settings", &e);
                }
            }
        });
    }

    /// What the sidebar's foot leads to: General's Diagnostics.
    fn to_diagnostics(&self) -> Result<()> {
        match self.option(super::general_diagnostics::NAME, "General") {
            Some(i) => self.jump(i),
            None => self.choose(pages::general()),
        }
    }

    /// Shows option `i` of the index: its page, its row in view, focused,
    /// flashed.
    pub fn jump(&self, i: usize) -> Result<()> {
        let index = &self.0.made.index;
        let asked = {
            let index = index.borrow();
            index.key(i).zip(index.get(i).map(|s| s.at.page))
        };
        let Some((key, page)) = asked else {
            return Ok(());
        };
        // Its row is in the page made now, not in one that went.
        self.ensure(page)?;
        let spot = {
            let index = index.borrow();
            let i = index.of(&key);
            i.and_then(|i| index.get(i)).map(|s| s.at.clone())
        };
        let Some(spot) = spot else {
            // The page no longer has it.
            return self.choose(page);
        };
        let Some(cx) = self.0.view.cx() else {
            return Ok(());
        };
        if spot.page != self.place().page {
            // Its page first; the row once the page has come, so the
            // flash shows whole.
            self.choose(spot.page)?;
            let Some(frame) = self.frame(spot.page) else {
                return Ok(());
            };
            let weak = Rc::downgrade(&self.0);
            cx.when_laid_out(move || {
                frame.when_come(move || {
                    if let Some(inner) = weak.upgrade() {
                        let _ = SettingsWindow(inner).reach(spot);
                    }
                });
            });
            return Ok(());
        }
        self.reach(spot)
    }

    /// Brings `spot`'s row into view, focuses it (or its control) and
    /// flashes it.
    fn reach(&self, spot: Spot) -> Result<()> {
        // The focus brings its own node into view, a row's control alone;
        // the row after it, so that it shows whole.
        let control = spot.control.unwrap_or(spot.row);
        let takes = self
            .0
            .view
            .with_tree(|tree| self.0.window.focusable_in(tree, control))
            .flatten();
        self.0.window.focus(takes, Some(true));
        if let Some(scroll) = &spot.scroll {
            self.0
                .view
                .with_tree(|tree| scroll.bring_into_view(tree, spot.row, true));
        }
        let Some(cx) = self.0.view.cx() else {
            return Ok(());
        };
        let view = self.0.view.clone();
        cx.when_laid_out(move || {
            let _ = view.flash(spot.row);
        });
        Ok(())
    }
}

fn build(b: &mut Builder, content: &Content, made: &Made, overview: &Overview) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let place = made.place();
    let fill = || Props::aligned(Align::Stretch, Align::Stretch);

    // The title bar: the caption buttons; the sidebar shows the mark and
    // the name.
    let words = Words {
        title: "",
        minimize: tr("Minimise"),
        maximize: tr("Maximise"),
        restore: tr("Restore"),
        close: tr("Close"),
    };
    let bar = TitleBar::new(&cx, b.tree(), &words, None)?;
    bar.set_name("VANTA");
    let node = bar.node();
    let top = b.top();
    b.tree().append(top, node);
    let props = b.tree().props(node);
    b.tree().set_props(
        node,
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    bar.use_tips(b.tips())?;
    b.live(bar);

    // The sidebar from the window's top, the pages beside it.
    let row = b
        .tree()
        .add(Kind::Stack(Stack::row().align(Align::Stretch)), fill());
    let page = b.page();
    b.tree().append(page, row);
    let side_words = sidebar::Words {
        name: tr("Pages"),
        app: "VANTA",
        collapse: tr("Collapse the sidebar"),
        expand: tr("Expand the sidebar"),
        search: tr("Search settings"),
        keys: &["Ctrl", "K"],
        status: tr("Diagnostics"),
        version: env!("CARGO_PKG_VERSION"),
    };
    let side = Sidebar::new(
        &cx,
        b.tree(),
        &side_words,
        mark(cx.colour(TEXT_PRIMARY))?,
        &pages::sidebar(),
        place.page,
    )?;
    b.tree().append(row, side.node());
    side.use_tips(b.tips())?;
    side.set_status(Tone::Neutral, tr("Diagnostics"))?;
    if place.collapsed {
        side.set_collapsed(true)?;
    }
    b.live(side.clone());
    let edge = Edge::new(&cx, b.tree());
    b.tree().append(row, edge.node());
    b.still(edge);
    let room = b.tree().add(
        Kind::Padding(Insets {
            top: HEIGHT,
            ..Insets::all(0.0)
        }),
        Props {
            flex: 1.0,
            ..fill()
        },
    );
    b.tree().append(row, room);
    let stack = b.tree().add(Kind::Overlay, fill());
    b.tree().append(room, stack);

    // The page shown; the others when they are wanted
    // ([`SettingsWindow::make_rest`]).
    made.stack.set(Some(stack));
    made.frames.borrow_mut().clear();
    made.empties.borrow_mut().clear();
    super::conflicts::begin(b);
    b.part(place.page, |b| {
        make_page(b, place.page, content, made, overview)
    })?;

    let layer = b.layer().clone();
    let p = Palette::new(
        &cx,
        &layer,
        b.tree(),
        tr("Search settings"),
        tr("Search settings"),
        tr("Type a setting's name, in Arabic or English"),
        tr("Nothing found"),
    )?;
    b.floating(p.clone());
    *made.palette.borrow_mut() = Some(p);
    *made.sidebar.borrow_mut() = Some(side);
    Ok(())
}

/// Makes page `i` into `b`, a part of the view: its frame, among the pages
/// when it is the one shown, and what it holds; its options take the place
/// of those the index had of it. Says its frame's node.
fn make_page(
    b: &mut Builder,
    i: usize,
    content: &Content,
    made: &Made,
    overview: &Overview,
) -> Result<NodeId> {
    let Some(page) = pages::all().nth(i) else {
        return Err(Error::from_hresult(E_INVALIDARG));
    };
    made.frames.borrow_mut().remove(&i);
    made.empties.borrow_mut().remove(&i);
    super::conflicts::leave(page.title);
    let frame = Frame::new(b, page)?;
    let node = frame.node();
    if let Some(stack) = made.stack.get().filter(|_| made.place.get().page == i) {
        b.tree().append(stack, node);
    }
    if i == pages::overview() {
        overview.build(b, &frame)?;
    }
    let mut index = Index::default();
    content(
        b,
        &Making {
            page: i,
            frame: &frame,
        },
        &mut index,
    )?;
    super::conflicts::made(b, page.title);
    if cfg!(debug_assertions) && b.tree().children(frame.groups()).is_empty() {
        let state = under_construction(b, page, frame.groups())?;
        made.empties.borrow_mut().insert(i, state);
    }
    if i == pages::overview() {
        frame.fit_whole(b.tree());
    } else {
        frame.fit(b.tree());
    }
    made.index
        .borrow_mut()
        .replace(|s| s.page == i, index, |s| s.page);
    made.known.borrow_mut().insert(i);
    made.frames.borrow_mut().insert(i, frame);
    Ok(node)
}

/// What a page with nothing in it yet says, in `groups`.
fn under_construction(b: &mut Builder, page: &pages::Page, groups: NodeId) -> Result<EmptyState> {
    let cx = Rc::clone(b.cx());
    let state = EmptyState::new(
        &cx,
        b.tree(),
        page.icon,
        tr("This page is under construction."),
        tr("Open Overview"),
    )?;
    let node = state.node();
    let card = Card::new(&cx, b.tree(), 0.0)?;
    let props = b.tree().props(card.node());
    b.tree().set_props(
        card.node(),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    b.tree().append(groups, card.node());
    let content = card.content();
    b.still(card);
    b.tree().append(content, node);
    b.live(state.clone());
    Ok(state)
}
