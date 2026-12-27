//! Menus (`02` §7): Frosted glass in a window of their own (see [`Layer`]
//! and [`crate::popup`]); items with an icon or a check mark, a label and
//! a key hint; submenus and separators. A select's list is one too
//! ([`Menu::list`]): its items are options, the chosen one on
//! `accent.soft` (`02` §1) with the accent's bar on its leading edge
//! (Windows 11's lists), and a character typed goes to the next option
//! that starts with it.
//!
//! As Windows' menus (`02` is silent; `00` §0.2 (c)):
//! - The current item shows the hover plate; there is no focus ring. The
//!   pointer makes the item it rests on current; leaving it, none is,
//!   unless its submenu is open.
//! - The menu on top takes the keys. Up and Down go to the item before or
//!   after that can be chosen, round from the ends; Home and End to the
//!   first and the last. Enter or Space chooses. On a submenu's item, they
//!   and the arrow towards the end (Right; Left right to left) open the
//!   submenu on its first item; the other arrow closes a submenu. Escape
//!   closes the menu on top.
//! - A submenu opens once the pointer has rested on its item for Windows'
//!   menu delay (`SPI_GETMENUSHOWDELAY`), at once when its item is
//!   clicked; resting as long on another item closes it.
//! - Choosing an item closes every open menu, then tells the app
//!   ([`Menu::on_pick`]); a check item turns over first.
//!
//! A menu may open with a header ([`Menu::with_header`]): a picture, a
//! title and a line under it, as a tray icon's menu names its app and what
//! it is doing. It is not an item: the keys and the pointer pass it by.
//!
//! Its items may be in groups under a heading ([`Item::heading`]: an app's
//! jump list, "Pinned", "Recent"), drawn as the sidebar's overlines
//! (`02` §9: `micro`, `text.secondary`); a heading is not an item either.
//! An item's picture may be pixels ([`Item::image`]: a file's or an app's
//! icon) instead of one of the icons.
//!
//! An item may turn something over and stay ([`Item::turning`], a tray
//! icon's "Mute the microphone"): its icon morphs into the other of its
//! pair (`02` §5), its label says what it does next, and the menu does not
//! close.
//!
//! Its items are drawn while it is open, those in sight and what is between
//! them (a list of the installed fonts has hundreds, and a page many
//! lists).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use windows::core::Result;
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETMENUSHOWDELAY, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows::UI::Composition::SpriteVisual;
use windows_numerics::Matrix3x2;

use super::layer::{Layer, Modality, Place, Popup, Style as PopupStyle};
use super::picture::{draw_pixels, Pixels};
use super::scroll::ScrollView;
use super::{
    label_line, line, muted, plate, rect, v2, v3, Access, Base, Checked, Context, Drawing, Handler,
    Look, Plate, Role, Widget, CLEAR,
};
use crate::glass::{Kind as GlassKind, Material};
use crate::icon::{draw, Icon};
use crate::input::{By, Chord, Event, Interactive, Key, Mods};
use crate::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree};
use crate::micro::Morph;
use crate::scene::Scene;
use crate::surface::Paint;
use crate::text::Style;
use crate::tokens::widget::{
    ICON_GAP, LABEL_GAP, MENU_HEADER, MENU_HINT_GAP, MENU_ICON, MENU_ITEM, MENU_ITEM_PAD,
    MENU_MARK, MENU_MIN, MENU_OVERLINE, MENU_PAD, MENU_SEPARATOR,
};
use crate::tokens::{accent_soft, radius, space, LINE_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY};
use crate::ui::tell;
use crate::window::Window;

/// Characters typed this close together make one prefix (as Windows'
/// lists).
const TYPE_AHEAD: Duration = Duration::from_secs(1);
const F4: Key = Key::f(4);

/// What an item does.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// Tells the app it was chosen.
    Action,
    /// Turns on or off, and tells the app.
    Check(bool),
    /// Turns something over and tells the app, the menu left open: whether
    /// it is on, and the icon and the label it has then.
    Turn(bool, Icon, String),
    /// Opens a submenu of these.
    Sub(Vec<Item>),
    /// A line between groups of items.
    Separator,
    /// The name of the group of items under it (see the module).
    Heading,
}

/// An item of a menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// What the app knows it by.
    pub id: u32,
    pub label: String,
    pub icon: Option<Icon>,
    /// Its picture in pixels, in place of an icon.
    pub image: Option<Rc<Pixels>>,
    /// Its shortcut, as the app writes it ("Ctrl+C").
    pub keys: Option<String>,
    pub enabled: bool,
    pub what: What,
}

impl Item {
    pub fn action(id: u32, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            icon: None,
            image: None,
            keys: None,
            enabled: true,
            what: What::Action,
        }
    }

    pub fn check(id: u32, label: impl Into<String>, on: bool) -> Self {
        Self {
            what: What::Check(on),
            ..Self::action(id, label)
        }
    }

    /// Shows its icon and `label` while it is off, `icon` and `then` while
    /// it is on; the icons are a pair of [`crate::micro::morphs`].
    pub fn turning(
        id: u32,
        (off, label): (Icon, impl Into<String>),
        (icon, then): (Icon, impl Into<String>),
        on: bool,
    ) -> Self {
        Self {
            icon: Some(off),
            what: What::Turn(on, icon, then.into()),
            ..Self::action(id, label)
        }
    }

    pub fn sub(label: impl Into<String>, items: Vec<Item>) -> Self {
        Self {
            what: What::Sub(items),
            ..Self::action(0, label)
        }
    }

    pub fn separator() -> Self {
        Self {
            what: What::Separator,
            ..Self::action(0, "")
        }
    }

    /// The name of the group of items under it.
    pub fn heading(label: impl Into<String>) -> Self {
        Self {
            what: What::Heading,
            ..Self::action(0, label)
        }
    }

    /// Shows `pixels` in place of an icon.
    pub fn image(self, pixels: Rc<Pixels>) -> Self {
        Self {
            image: Some(pixels),
            ..self
        }
    }

    pub fn icon(self, icon: Icon) -> Self {
        Self {
            icon: Some(icon),
            ..self
        }
    }

    pub fn keys(self, keys: impl Into<String>) -> Self {
        Self {
            keys: Some(keys.into()),
            ..self
        }
    }

    pub fn disabled(self) -> Self {
        Self {
            enabled: false,
            ..self
        }
    }

    fn choosable(&self) -> bool {
        self.enabled && !matches!(self.what, What::Separator | What::Heading)
    }

    /// It is not an item: nothing points at it or chooses it.
    fn passive(&self) -> bool {
        matches!(self.what, What::Separator | What::Heading)
    }
}

/// A menu's header (see the module).
pub struct Header {
    /// Draws the picture in a square of [`MENU_MARK`].
    pub mark: Paint,
    pub title: String,
    pub line: String,
}

struct HeaderRow {
    node: NodeId,
    base: Base,
    mark: Paint,
    title: String,
    line: String,
    drawing: RefCell<Option<Drawing>>,
}

/// What the user chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picked {
    pub id: u32,
    /// The new state of a check item, or of one that turns over.
    pub checked: Option<bool>,
}

/// Type-ahead in a list (as Windows' lists): characters typed within a
/// second of each other make a prefix, and the next item whose label
/// starts with it is the one; one character typed again and again goes
/// round the items that start with it.
#[derive(Default)]
pub(super) struct TypeAhead {
    typed: String,
    at: Option<Instant>,
}

impl TypeAhead {
    /// The item `c` goes to from `from`, of those `usable`.
    pub(super) fn find(
        &mut self,
        c: char,
        labels: &[&str],
        from: Option<usize>,
        usable: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        let now = Instant::now();
        if self.at.is_none_or(|t| now.duration_since(t) > TYPE_AHEAD) {
            self.typed.clear();
        }
        self.at = Some(now);
        self.typed.extend(c.to_lowercase());
        let first = self.typed.chars().next()?;
        let repeated = self.typed.chars().all(|t| t == first);
        let prefix = if repeated {
            first.to_string()
        } else {
            self.typed.clone()
        };
        let n = labels.len();
        // A longer prefix may still fit the current one; a new start moves
        // on from it.
        let skip = usize::from(repeated || from.is_none());
        let start = from.map_or(0, |f| f + skip);
        (0..n)
            .map(|k| (start + k) % n)
            .find(|&k| usable(k) && labels[k].to_lowercase().starts_with(&prefix))
    }
}

/// How long the pointer rests on a submenu's item before it opens.
fn menu_delay() -> Duration {
    let mut ms = 400u32;
    // SAFETY: the system writes one u32 into `ms`.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETMENUSHOWDELAY,
            0,
            Some((&mut ms as *mut u32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if read.is_err() {
        ms = 400;
    }
    Duration::from_millis(u64::from(ms))
}

/// A menu (see the module). Cloning gives another handle to the same one.
#[derive(Clone)]
pub struct Menu(Rc<Inner>);

struct Row {
    node: NodeId,
    base: Base,
    item: Item,
    /// Left out by a combo box's filter.
    hidden: Cell<bool>,
    checked: Cell<bool>,
    sub: RefCell<Option<Menu>>,
    shown: RefCell<Option<Shown>>,
    /// The icon of one that turns over, while it is drawn.
    morph: RefCell<Option<Morph>>,
}

impl Row {
    /// What it is called now.
    fn label(&self) -> &str {
        match &self.item.what {
            What::Turn(_, _, then) if self.checked.get() => then,
            _ => &self.item.label,
        }
    }

    /// The icon it shows now.
    fn icon(&self) -> Option<Icon> {
        match self.item.what {
            What::Turn(_, on, _) if self.checked.get() => Some(on),
            _ => self.item.icon,
        }
    }
}

enum Shown {
    Item(Plate, Drawing),
    Separator(SpriteVisual),
}

struct Inner {
    cx: Rc<Context>,
    me: Weak<Inner>,
    popup: Popup,
    header: Option<HeaderRow>,
    /// A list's: it scrolls when the window is too short for it.
    scroll: Option<ScrollView>,
    rows: Vec<Row>,
    /// Some item has an icon or a check mark: every label starts after
    /// their column.
    marks: bool,
    /// A select's list (see the module).
    list: bool,
    /// The menu it opens from, and its item there.
    parent: Option<(Weak<Inner>, usize)>,
    /// A combo box's list: the focus stays in the field, which moves the
    /// current option.
    keeps_focus: Cell<bool>,
    name: String,
    current: Cell<Option<usize>>,
    /// A list's chosen option.
    chosen: Cell<Option<usize>>,
    /// Tells a submenu waiting to open or close from a later one.
    wait: Cell<u64>,
    typed: RefCell<TypeAhead>,
    /// The app's, shared by a menu and its submenus.
    picked: Rc<Handler<Picked>>,
    /// Told an item was clicked with the right button; the menu's that the
    /// others open from.
    asked: Handler<u32>,
    closed: Handler<()>,
}

impl Menu {
    /// A menu of `items` in `layer`; `name` is what it is to assistive
    /// technology.
    pub fn new(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        name: impl Into<String>,
        items: Vec<Item>,
    ) -> Result<Self> {
        Self::make(
            cx,
            layer,
            tree,
            name.into(),
            None,
            items,
            None,
            false,
            Rc::default(),
        )
    }

    /// A menu of `items` under `header` (see the module).
    pub fn with_header(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        name: impl Into<String>,
        header: Header,
        items: Vec<Item>,
    ) -> Result<Self> {
        Self::make(
            cx,
            layer,
            tree,
            name.into(),
            Some(header),
            items,
            None,
            false,
            Rc::default(),
        )
    }

    /// A select's list of `options`: an option's id is its index.
    pub fn list(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        name: impl Into<String>,
        options: &[String],
    ) -> Result<Self> {
        let items = options
            .iter()
            .enumerate()
            .map(|(i, o)| Item::action(i as u32, o.clone()))
            .collect();
        Self::make(
            cx,
            layer,
            tree,
            name.into(),
            None,
            items,
            None,
            true,
            Rc::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn make(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        name: String,
        header: Option<Header>,
        items: Vec<Item>,
        parent: Option<(Weak<Inner>, usize)>,
        list: bool,
        picked: Rc<Handler<Picked>>,
    ) -> Result<Self> {
        let column = tree.add(
            Kind::Stack(Stack::column().align(Align::Stretch)),
            Props {
                min: Size::new(MENU_MIN, 0.0),
                ..Props::default()
            },
        );
        let header = match header {
            Some(h) => {
                let node = tree.add(
                    Kind::Leaf(Leaf::Fixed(Size::new(0.0, MENU_HEADER))),
                    Props::default(),
                );
                tree.append(column, node);
                let base = Base::new(cx, node, radius::SM)?;
                base.without_ring();
                Some(HeaderRow {
                    node,
                    base,
                    mark: h.mark,
                    title: h.title,
                    line: h.line,
                    drawing: RefCell::default(),
                })
            }
            None => None,
        };
        let marks = items
            .iter()
            .any(|i| i.icon.is_some() || i.image.is_some() || matches!(i.what, What::Check(_)));
        let mut subs = Vec::new();
        let mut rows = Vec::new();
        for mut item in items {
            let high = if item.what == What::Separator {
                MENU_SEPARATOR
            } else {
                MENU_ITEM
            };
            let node = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(0.0, high))),
                Props::default(),
            );
            tree.append(column, node);
            subs.push(match &mut item.what {
                What::Sub(v) => Some(std::mem::take(v)),
                _ => None,
            });
            let base = Base::new(cx, node, radius::SM)?;
            base.without_ring();
            rows.push(Row {
                node,
                base,
                hidden: Cell::new(false),
                checked: Cell::new(matches!(
                    item.what,
                    What::Check(true) | What::Turn(true, ..)
                )),
                item,
                sub: RefCell::default(),
                shown: RefCell::default(),
                morph: RefCell::default(),
            });
        }
        let scroll = if list {
            Some(ScrollView::new(cx, tree, column, &name)?)
        } else {
            None
        };
        let content = scroll.as_ref().map_or(column, |s| s.node());
        let popup = Popup::new(
            cx,
            layer,
            tree,
            content,
            PopupStyle {
                pad: Insets::all(MENU_PAD),
                modality: Modality::Light,
                scrim: false,
                material: Material::new(GlassKind::Frosted),
                radius: radius::MD,
                // In a window of its own, as Windows' menus are.
                apart: true,
            },
        )?;
        if let Some((p, _)) = parent
            .as_ref()
            .and_then(|(p, i)| p.upgrade().map(|p| (p, *i)))
        {
            popup.nest(&p.popup);
        }
        let inner = Rc::new_cyclic(|me| Inner {
            cx: Rc::clone(cx),
            me: Weak::clone(me),
            popup,
            header,
            scroll,
            rows,
            marks,
            list,
            parent,
            keeps_focus: Cell::new(false),
            name,
            current: Cell::new(None),
            chosen: Cell::new(None),
            wait: Cell::new(0),
            typed: RefCell::default(),
            picked: Rc::clone(&picked),
            asked: Handler::default(),
            closed: Handler::default(),
        });
        for (i, row) in inner.rows.iter().enumerate() {
            if row.item.what == What::Separator {
                continue;
            }
            let weak = Weak::clone(&inner.me);
            tree.set_kind(
                row.node,
                Kind::Leaf(Leaf::Measured(Rc::new(move |_| {
                    weak.upgrade().map_or(Size::ZERO, |m| m.measure(i))
                }))),
            );
        }
        if let Some(h) = &inner.header {
            let weak = Weak::clone(&inner.me);
            tree.set_kind(
                h.node,
                Kind::Leaf(Leaf::Measured(Rc::new(move |_| {
                    weak.upgrade().map_or(Size::ZERO, |m| m.measure_header())
                }))),
            );
        }
        // After its own popup: theirs go over it.
        for (i, items) in subs.into_iter().enumerate() {
            if let Some(items) = items {
                let label = inner.rows[i].item.label.clone();
                let sub = Self::make(
                    cx,
                    layer,
                    tree,
                    label,
                    None,
                    items,
                    Some((Weak::clone(&inner.me), i)),
                    false,
                    Rc::clone(&picked),
                )?;
                *inner.rows[i].sub.borrow_mut() = Some(sub);
            }
        }
        let weak = Weak::clone(&inner.me);
        inner.popup.on_close(move || {
            if let Some(me) = weak.upgrade() {
                me.closing();
            }
        });
        let weak = Weak::clone(&inner.me);
        inner.popup.on_hidden(move || {
            if let Some(me) = weak.upgrade() {
                if let Err(e) = me.undraw() {
                    me.cx.ui.report(&e);
                }
            }
        });
        Ok(Self(inner))
    }

    /// `f` is called with what the user chose (in it or a submenu).
    pub fn on_pick(&self, f: impl Fn(Picked) + 'static) {
        self.0.picked.set(f);
    }

    /// `f` is called with the id of an item (its or a submenu's) clicked
    /// with the right button, once every open menu closed: what it stands
    /// for has a menu of its own.
    pub fn on_context(&self, f: impl Fn(u32) + 'static) {
        self.0.asked.set(f);
    }

    /// `f` is called when it closes.
    pub fn on_close(&self, f: impl Fn() + 'static) {
        self.0.closed.set(move |()| f());
    }

    /// Opens it at `place`: from the keyboard, on its first item (a list:
    /// on the chosen option).
    pub fn open(&self, window: &Window, place: Place, keyboard: bool) {
        let me = &self.0;
        if me.popup.is_open() {
            return;
        }
        me.wait.set(me.wait.get() + 1);
        let at = if me.keeps_focus.get() {
            None
        } else if me.list {
            me.chosen
                .get()
                .filter(|&i| me.usable(i))
                .or_else(|| me.first())
        } else if keyboard {
            me.first()
        } else {
            None
        };
        tell(me.set_current(at));
        // A list's chosen option gets the focus even from the pointer: it
        // is brought into view.
        let focus = if me.list || keyboard { at } else { None };
        me.popup
            .open(window, place, focus.map(|i| me.rows[i].node), keyboard);
    }

    /// Closes it and every submenu open from it.
    pub fn close(&self) -> Result<()> {
        self.0.popup.close()
    }

    pub fn is_open(&self) -> bool {
        self.0.popup.is_open()
    }

    /// The popup it is on.
    pub fn popup(&self) -> &Popup {
        &self.0.popup
    }

    /// It is at least `w` wide (a select's list: the select's width).
    pub fn set_min_width(&self, w: f32) {
        self.0.popup.set_min_width(w);
    }

    /// The current item's index, if any.
    pub fn current(&self) -> Option<usize> {
        self.0.current.get()
    }

    /// Makes item `i` current (the Gallery's pictures).
    pub fn set_current(&self, i: Option<usize>) -> Result<()> {
        self.0.set_current(i)
    }

    /// Item `i`'s node.
    pub fn item_node(&self, i: usize) -> NodeId {
        self.0.rows[i].node
    }

    /// Item `i`'s submenu.
    pub fn submenu(&self, i: usize) -> Option<Menu> {
        self.0.rows[i].sub.borrow().clone()
    }

    /// Opens item `i`'s submenu (the Gallery's pictures).
    pub fn open_submenu(&self, window: &Window, i: usize) -> Result<()> {
        self.0.open_sub(window, i, false)
    }

    /// Whether check item `id`, or one that turns over, is on.
    pub fn checked(&self, id: u32) -> Option<bool> {
        self.0.find(id).map(|(m, i)| m.rows[i].checked.get())
    }

    /// Turns check item `id`, or one that turns over, on or off.
    pub fn set_checked(&self, id: u32, on: bool) -> Result<()> {
        if let Some((m, i)) = self.0.find(id) {
            m.turn(i, on)?;
        }
        Ok(())
    }

    /// A list's chosen option.
    pub fn chosen(&self) -> Option<usize> {
        self.0.chosen.get()
    }

    /// Makes option `i` the chosen one (it shows on `accent.soft`).
    pub fn set_chosen(&self, i: Option<usize>) -> Result<()> {
        self.0.choose_option(i)
    }

    /// Option `i`'s label.
    pub fn label(&self, i: usize) -> &str {
        self.0.rows[i].label()
    }

    pub fn len(&self) -> usize {
        self.0.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.rows.is_empty()
    }

    /// Where its plate is in the window, while it is open.
    pub fn rect(&self, tree: &Tree) -> Option<Rect> {
        self.0.popup.rect(tree)
    }

    /// A combo box's list: the focus stays in `field`, which takes input
    /// while the list is open and moves its current option
    /// ([`Menu::step_quietly`]).
    pub(super) fn keep_focus_in(&self, field: NodeId) {
        self.0.keeps_focus.set(true);
        self.0.popup.keep(field);
    }

    /// Makes the option `dir` on from the current one current, the focus
    /// left where it is.
    pub(super) fn step_quietly(&self, dir: isize) -> Result<()> {
        let to = self.0.next(dir);
        if to.is_some() {
            self.0.set_current(to)?;
        }
        Ok(())
    }

    /// Chooses the current option, as a click on it would.
    pub(super) fn choose_current(&self, window: &Window) -> Result<bool> {
        match self.0.current.get() {
            Some(i) => {
                self.0.choose(window, i, true)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Shows only the items whose label `keep` takes; how many show.
    pub fn filter(&self, keep: impl Fn(&str) -> bool) -> usize {
        let me = &self.0;
        let mut shown = 0;
        let mut changed = Vec::new();
        for row in &me.rows {
            let hide = !keep(&row.item.label);
            if row.hidden.replace(hide) != hide {
                changed.push(row.node);
                tell(row.base.root.SetIsVisible(!hide));
            }
            shown += usize::from(!hide);
        }
        if me.current.get().is_some_and(|i| me.rows[i].hidden.get()) {
            tell(me.set_current(None));
        }
        if !changed.is_empty() {
            me.cx.change_tree(move |tree| {
                for n in changed {
                    let props = tree.props(n);
                    tree.set_props(n, props);
                }
            });
        }
        shown
    }
}

impl Inner {
    fn parent(&self) -> Option<(Rc<Inner>, usize)> {
        self.parent
            .as_ref()
            .and_then(|(p, i)| p.upgrade().map(|p| (p, *i)))
    }

    /// The menu the chain opened from.
    fn root(self: &Rc<Self>) -> Rc<Inner> {
        let mut at = Rc::clone(self);
        while let Some((p, _)) = at.parent() {
            at = p;
        }
        at
    }

    fn subs(&self) -> Vec<Menu> {
        self.rows
            .iter()
            .filter_map(|r| r.sub.borrow().clone())
            .collect()
    }

    /// The item with node `n`.
    fn row(&self, n: NodeId) -> Option<usize> {
        self.rows.iter().position(|r| r.node == n)
    }

    /// Whether `n` is an item of it or of a menu open from it.
    fn owns(&self, n: NodeId) -> bool {
        self.row(n).is_some() || self.subs().iter().any(|s| s.0.owns(n))
    }

    /// The menu and item with id `id`, here or in a submenu.
    fn find(self: &Rc<Self>, id: u32) -> Option<(Rc<Inner>, usize)> {
        for (i, row) in self.rows.iter().enumerate() {
            if row.item.id == id
                && matches!(
                    row.item.what,
                    What::Action | What::Check(_) | What::Turn(..)
                )
            {
                return Some((Rc::clone(self), i));
            }
            if let Some(sub) = row.sub.borrow().as_ref() {
                if let Some(found) = sub.0.find(id) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// Whether item `i` can be chosen now.
    fn usable(&self, i: usize) -> bool {
        self.rows[i].item.choosable() && !self.rows[i].hidden.get()
    }

    fn first(&self) -> Option<usize> {
        (0..self.rows.len()).find(|&i| self.usable(i))
    }

    fn last(&self) -> Option<usize> {
        (0..self.rows.len()).rev().find(|&i| self.usable(i))
    }

    /// The item `dir` on from the current one that can be chosen, round
    /// from the ends.
    fn next(&self, dir: isize) -> Option<usize> {
        let n = self.rows.len() as isize;
        let mut k = match self.current.get() {
            Some(c) => c as isize,
            None if dir > 0 => -1,
            None => n,
        };
        for _ in 0..n {
            k = (k + dir).rem_euclid(n);
            if self.usable(k as usize) {
                return Some(k as usize);
            }
        }
        None
    }

    /// The item whose submenu is open.
    fn open_from(&self) -> Option<usize> {
        self.rows
            .iter()
            .position(|r| r.sub.borrow().as_ref().is_some_and(Menu::is_open))
    }

    fn measure_header(&self) -> Size {
        let Some(h) = &self.header else {
            return Size::ZERO;
        };
        let cx = &self.cx;
        let text = cx
            .measure(&h.title, Style::BODY_STRONG)
            .max(cx.measure(&h.line, Style::CAPTION));
        Size::new(
            (2.0 * MENU_ITEM_PAD + MENU_MARK + LABEL_GAP + text).ceil(),
            MENU_HEADER,
        )
    }

    /// The header: the picture at the start, the title over the line
    /// after it, the two in the middle of its height.
    fn paint_header(&self, dc: &ID2D1DeviceContext, size: WinSize) -> Result<()> {
        let Some(h) = &self.header else {
            return Ok(());
        };
        let cx = &self.cx;
        let (w, high) = (size.Width, size.Height);
        let x = cx.snap(cx.x(MENU_ITEM_PAD, MENU_MARK, w));
        let y = cx.snap((high - MENU_MARK) / 2.0);
        let mut t = Matrix3x2::default();
        // SAFETY: the context being drawn; its transform is put back.
        unsafe {
            dc.GetTransform(&mut t);
            dc.SetTransform(&(Matrix3x2::translation(x, y) * t));
        }
        let drawn = (h.mark)(
            dc,
            WinSize {
                Width: MENU_MARK,
                Height: MENU_MARK,
            },
        );
        // SAFETY: as above.
        unsafe { dc.SetTransform(&t) };
        drawn?;
        let start = MENU_ITEM_PAD + MENU_MARK + LABEL_GAP;
        let room = (w - start - MENU_ITEM_PAD).max(0.0);
        let title = super::line_height(cx, Style::BODY_STRONG);
        let under = super::line_height(cx, Style::CAPTION);
        let top = (high - title - under) / 2.0;
        line(
            cx,
            dc,
            &h.title,
            Style::BODY_STRONG,
            cx.colour(TEXT_PRIMARY),
            start,
            top + title / 2.0,
            room,
            w,
        )?;
        line(
            cx,
            dc,
            &h.line,
            Style::CAPTION,
            cx.colour(TEXT_SECONDARY),
            start,
            top + title + under / 2.0,
            room,
            w,
        )
    }

    fn measure(&self, i: usize) -> Size {
        let row = &self.rows[i];
        if row.hidden.get() {
            return Size::ZERO;
        }
        let cx = &self.cx;
        if row.item.what == What::Heading {
            let w = 2.0 * MENU_ITEM_PAD + cx.measure(&row.item.label, Style::MICRO);
            return Size::new(w.ceil(), MENU_OVERLINE);
        }
        let mut label = cx.measure(&row.item.label, Style::BODY);
        if let What::Turn(_, _, then) = &row.item.what {
            // As wide either way.
            label = label.max(cx.measure(then, Style::BODY));
        }
        let mut w = 2.0 * MENU_ITEM_PAD + label;
        if self.marks {
            w += MENU_ICON + LABEL_GAP;
        }
        if let Some(keys) = &row.item.keys {
            w += MENU_HINT_GAP + cx.measure(keys, Style::CAPTION);
        }
        if matches!(row.item.what, What::Sub(_)) {
            w += ICON_GAP + MENU_ICON;
        }
        Size::new(w.ceil(), MENU_ITEM)
    }

    fn look(&self, i: usize) -> Look {
        let fill = if self.list && self.chosen.get() == Some(i) {
            accent_soft(self.cx.accent, self.cx.theme)
        } else {
            CLEAR
        };
        Look::new(radius::SM, fill, None).flat()
    }

    fn paint(&self, i: usize, dc: &ID2D1DeviceContext, size: WinSize) -> Result<()> {
        let row = &self.rows[i];
        let cx = &self.cx;
        let (w, h) = (size.Width, size.Height);
        let (text, quiet) = if row.item.enabled {
            (cx.colour(TEXT_PRIMARY), cx.colour(TEXT_SECONDARY))
        } else {
            (muted(cx), muted(cx))
        };
        if self.list && self.chosen.get() == Some(i) {
            // The chosen option's bar on its leading edge, as the
            // sidebar's (Windows 11's lists).
            use crate::tokens::sidebar::{BAR, BAR_HEIGHT};
            let x = cx.snap(cx.x(0.0, BAR, w));
            let y = cx.snap((h - BAR_HEIGHT) / 2.0);
            plate(
                dc,
                rect(x, y, BAR, BAR_HEIGHT),
                [BAR / 2.0; 4],
                cx.accent,
                None,
            )?;
        }
        if row.item.what == What::Heading {
            // Its words at its foot, as the sidebar's overlines.
            let micro = super::line_height(cx, Style::MICRO);
            let y = MENU_OVERLINE - space::SCALE[1] - micro / 2.0;
            let room = (w - 2.0 * MENU_ITEM_PAD).max(0.0);
            return label_line(
                cx,
                dc,
                &row.item.label,
                Style::MICRO,
                cx.colour(TEXT_SECONDARY),
                MENU_ITEM_PAD,
                y,
                room,
                w,
            );
        }
        let top = cx.snap((h - MENU_ICON) / 2.0);
        let mut start = MENU_ITEM_PAD;
        if self.marks {
            let mark = match row.item.what {
                What::Check(_) => row.checked.get().then_some(Icon::Check),
                // It is there of its own ([`Row::morph`]).
                What::Turn(..) => None,
                _ => row.item.icon,
            };
            let x = cx.snap(cx.x(start, MENU_ICON, w));
            if let Some(icon) = mark {
                draw(dc, icon, (x, top), MENU_ICON, text, cx.direction)?;
            } else if let Some(p) = &row.item.image {
                draw_pixels(dc, p, (x, top, MENU_ICON, MENU_ICON))?;
            }
            start += MENU_ICON + LABEL_GAP;
        }
        let mut end = w - MENU_ITEM_PAD;
        if matches!(row.item.what, What::Sub(_)) {
            end -= MENU_ICON;
            let x = cx.snap(cx.x(end, MENU_ICON, w));
            draw(
                dc,
                Icon::ChevronRight,
                (x, top),
                MENU_ICON,
                quiet,
                cx.direction,
            )?;
            end -= ICON_GAP;
        }
        if let Some(keys) = &row.item.keys {
            let kw = cx.measure(keys, Style::CAPTION);
            end -= kw;
            line(cx, dc, keys, Style::CAPTION, quiet, end, h / 2.0, kw, w)?;
            end -= MENU_HINT_GAP;
        }
        let room = (end - start).max(0.0);
        label_line(
            cx,
            dc,
            row.label(),
            Style::BODY,
            text,
            start,
            h / 2.0,
            room,
            w,
        )
    }

    /// Turns row `i` on or off.
    fn turn(&self, i: usize, on: bool) -> Result<()> {
        let row = &self.rows[i];
        if row.checked.replace(on) == on {
            return Ok(());
        }
        if let (Some(morph), Some(icon)) = (row.morph.borrow().as_ref(), row.icon()) {
            morph.set(icon)?;
        }
        self.repaint(i)
    }

    /// The icon of row `i`, which turns over, where [`Inner::paint`] draws
    /// the others'.
    fn draw_morph(&self, i: usize) -> Result<()> {
        let (cx, row) = (&self.cx, &self.rows[i]);
        let (What::Turn(_, on, _), Some(off), Some(shown)) =
            (&row.item.what, row.item.icon, row.icon())
        else {
            return Ok(());
        };
        let colour = match row.item.enabled {
            true => cx.colour(TEXT_PRIMARY),
            false => muted(cx),
        };
        let morph = Morph::new(&cx.ui, (off, *on), shown, MENU_ICON, colour, cx.direction)?;
        row.base.root.Children()?.InsertAtTop(morph.visual())?;
        *row.morph.borrow_mut() = Some(morph);
        self.place_morph(row)
    }

    fn place_morph(&self, row: &Row) -> Result<()> {
        let cx = &self.cx;
        let (w, h) = row.base.size();
        match row.morph.borrow().as_ref() {
            Some(morph) => morph.visual().SetOffset(v3(
                cx.snap(cx.x(MENU_ITEM_PAD, MENU_ICON, w)),
                cx.snap((h - MENU_ICON) / 2.0),
            )),
            None => Ok(()),
        }
    }

    fn repaint(&self, i: usize) -> Result<()> {
        if let Some(Shown::Item(_, drawing)) = self.rows[i].shown.borrow().as_ref() {
            drawing.repaint()?;
        }
        Ok(())
    }

    /// Draws the items in sight that are not drawn yet, and those between
    /// them and the ones drawn (the list passes them as it scrolls).
    fn draw_items(&self, tree: &Tree) -> Result<()> {
        let room = self.scroll.as_ref().map(|s| tree.absolute(s.scroll_node()));
        let wanted = |row: &Row| {
            let r = row.base.frame();
            row.shown.borrow().is_some()
                || (!row.hidden.get()
                    && room.is_none_or(|v| r.h > 0.0 && r.y < v.y + v.h && r.y + r.h > v.y))
        };
        let Some(first) = self.rows.iter().position(wanted) else {
            return Ok(());
        };
        let last = self.rows.iter().rposition(wanted).unwrap_or(first);
        for i in first..=last {
            let row = &self.rows[i];
            if !row.hidden.get() && row.shown.borrow().is_none() {
                self.draw_item(i)?;
            }
        }
        Ok(())
    }

    fn draw_item(&self, i: usize) -> Result<()> {
        let (cx, row) = (&self.cx, &self.rows[i]);
        let shown = if row.item.what == What::Separator {
            let hair = cx.plate(Look::new(0.0, cx.colour(LINE_SUBTLE), None), false)?;
            Shown::Separator(cx.sprite(&row.base.root, &hair, (0.0, 0.0))?)
        } else {
            let plate = Plate::new(cx, &row.base.root, self.look(i))?;
            plate.hover(self.current.get() == Some(i), false)?;
            let weak = Weak::clone(&self.me);
            let drawing = Drawing::new(
                cx,
                &row.base.root,
                row.base.size(),
                Box::new(move |dc, size| match weak.upgrade() {
                    Some(me) => me.paint(i, dc, size),
                    None => Ok(()),
                }),
            )?;
            Shown::Item(plate, drawing)
        };
        *row.shown.borrow_mut() = Some(shown);
        self.draw_morph(i)
    }

    /// Lets what its items drew go: it is hidden.
    fn undraw(&self) -> Result<()> {
        for row in &self.rows {
            if row.shown.take().is_some() {
                row.morph.take();
                row.base.root.Children()?.RemoveAll()?;
            }
        }
        Ok(())
    }

    /// Sizes what each item shows to its frame.
    fn arrange(&self) -> Result<()> {
        if let Some(h) = &self.header {
            if let Some(d) = h.drawing.borrow().as_ref() {
                d.resize(&self.cx, h.base.size())?;
            }
        }
        let px = 1.0 / self.cx.scale;
        for row in &self.rows {
            let (w, h) = row.base.size();
            match row.shown.borrow().as_ref() {
                Some(Shown::Item(_, drawing)) => {
                    drawing.resize(&self.cx, (w, h))?;
                    self.place_morph(row)?;
                }
                Some(Shown::Separator(hair)) => {
                    hair.SetSize(v2(w, px))?;
                    hair.SetOffset(v3(0.0, self.cx.snap((h - px) / 2.0)))?;
                }
                None => {}
            }
        }
        Ok(())
    }

    /// Shows the current item's plate (with `m.snap` while it is open).
    fn light(&self, i: usize) -> Result<()> {
        if let Some(Shown::Item(plate, _)) = self.rows[i].shown.borrow().as_ref() {
            plate.hover(self.current.get() == Some(i), self.popup.is_open())?;
        }
        Ok(())
    }

    fn set_current(&self, to: Option<usize>) -> Result<()> {
        let was = self.current.replace(to);
        if was != to {
            for i in [was, to].into_iter().flatten() {
                self.light(i)?;
            }
        }
        Ok(())
    }

    fn choose_option(&self, to: Option<usize>) -> Result<()> {
        let was = self.chosen.replace(to);
        if was != to {
            for i in [was, to].into_iter().flatten() {
                if let Some(Shown::Item(plate, _)) = self.rows[i].shown.borrow().as_ref() {
                    plate.set_look(&self.cx, self.look(i))?;
                }
            }
        }
        Ok(())
    }

    /// Goes to item `k` from the keyboard.
    fn go(&self, window: &Window, k: Option<usize>) -> Result<()> {
        let Some(k) = k else {
            return Ok(());
        };
        self.set_current(Some(k))?;
        if !self.keeps_focus.get() {
            window.focus(Some(self.rows[k].node), Some(true));
        }
        Ok(())
    }

    /// Goes `dir` items on from the current one, round from the ends.
    fn step(&self, window: &Window, dir: isize) -> Result<()> {
        self.go(window, self.next(dir))
    }

    /// Runs `f` once the pointer has rested for the menu delay, unless
    /// something else is asked for first.
    fn after_delay(&self, f: impl FnOnce(&Inner) -> Result<()> + 'static) {
        let n = self.wait.get() + 1;
        self.wait.set(n);
        let weak = Weak::clone(&self.me);
        let asked = self.cx.ui.after(menu_delay(), move || {
            if let Some(me) = weak.upgrade() {
                if me.wait.get() == n && me.popup.is_open() {
                    tell(f(&me));
                }
            }
        });
        tell(asked);
    }

    fn hover(&self, window: &Window, i: usize, on: bool) -> Result<()> {
        let row = &self.rows[i];
        row.base.set_hovered(on);
        if on {
            // The menu it opened from keeps its item and this menu open.
            if let Some((p, at)) = self.parent() {
                p.wait.set(p.wait.get() + 1);
                p.set_current(Some(at))?;
            }
            self.set_current(Some(i))?;
            let open = self.open_from();
            let opens = matches!(row.item.what, What::Sub(_)) && row.item.enabled;
            if open != Some(i) && (opens || open.is_some()) {
                let window = window.clone();
                self.after_delay(move |me| {
                    if me.current.get() != Some(i) {
                        return Ok(());
                    }
                    if opens {
                        me.open_sub(&window, i, false)
                    } else {
                        me.close_subs()
                    }
                });
            } else if open == Some(i) {
                // Back on its item: it stays.
                self.wait.set(self.wait.get() + 1);
            }
        } else if self.current.get() == Some(i) && self.open_from() != Some(i) {
            self.wait.set(self.wait.get() + 1);
            self.set_current(None)?;
        }
        Ok(())
    }

    fn close_subs(&self) -> Result<()> {
        for sub in self.subs() {
            sub.close()?;
        }
        Ok(())
    }

    /// Opens item `i`'s submenu beside it: from the keyboard, on its first
    /// item.
    fn open_sub(&self, window: &Window, i: usize, keyboard: bool) -> Result<()> {
        let Some(sub) = self.rows[i].sub.borrow().clone() else {
            return Ok(());
        };
        if sub.is_open() {
            if keyboard {
                sub.0.go(window, sub.0.first())?;
            }
            return Ok(());
        }
        for (k, row) in self.rows.iter().enumerate() {
            if let Some(other) = row.sub.borrow().as_ref() {
                if k != i {
                    other.close()?;
                }
            }
        }
        self.set_current(Some(i))?;
        // What the focus goes back to when it closes.
        window.focus(Some(self.rows[i].node), None);
        sub.open(window, Place::Beside(self.rows[i].base.frame()), keyboard);
        Ok(())
    }

    /// The user chose item `i`.
    fn choose(self: &Rc<Self>, window: &Window, i: usize, keyboard: bool) -> Result<()> {
        let row = &self.rows[i];
        if !self.usable(i) {
            return Ok(());
        }
        let checked = match row.item.what {
            What::Turn(..) => {
                let on = !row.checked.get();
                self.turn(i, on)?;
                let id = row.item.id;
                self.picked.call(Picked {
                    id,
                    checked: Some(on),
                });
                return Ok(());
            }
            What::Sub(_) => return self.open_sub(window, i, keyboard),
            What::Separator | What::Heading => return Ok(()),
            What::Action => None,
            What::Check(_) => {
                let on = !row.checked.get();
                row.checked.set(on);
                self.repaint(i)?;
                Some(on)
            }
        };
        if self.list {
            self.choose_option(Some(i))?;
        }
        let id = row.item.id;
        self.root().popup.close()?;
        self.picked.call(Picked { id, checked });
        Ok(())
    }

    /// It closes: so do the menus open from it.
    fn closing(&self) {
        self.wait.set(self.wait.get() + 1);
        for sub in self.subs() {
            if let Err(e) = sub.close() {
                self.cx.ui.report(&e);
            }
        }
        if let Some((p, at)) = self.parent() {
            // Its item stays current only while the pointer is on it.
            if !p.rows[at].base.hovered() && p.current.get() == Some(at) && !p.popup.is_open() {
                tell(p.set_current(None));
            }
        }
        self.closed.call(());
    }

    /// Whether a key that went to `at` is this menu's: it is on top, and
    /// the focus is in its chain of menus or nowhere.
    fn takes_keys(self: &Rc<Self>, at: Option<NodeId>) -> bool {
        self.popup.on_top() && at.is_none_or(|n| self.root().owns(n))
    }

    fn key(self: &Rc<Self>, window: &Window, chord: Chord) -> Result<bool> {
        let alt = Mods {
            alt: true,
            ..Mods::NONE
        };
        if self.list && chord.mods == alt && matches!(chord.key, Key::UP | Key::DOWN) {
            // Alt+Up or Alt+Down closes a list, as Windows' combo boxes.
            self.popup.close()?;
            return Ok(true);
        }
        if chord.mods != Mods::NONE {
            return Ok(false);
        }
        let (onward, back) = if self.cx.rtl() {
            (Key::LEFT, Key::RIGHT)
        } else {
            (Key::RIGHT, Key::LEFT)
        };
        match chord.key {
            Key::DOWN => self.step(window, 1)?,
            Key::UP => self.step(window, -1)?,
            Key::HOME => self.go(window, self.first())?,
            Key::END => self.go(window, self.last())?,
            F4 if self.list => self.popup.close()?,
            Key::ENTER | Key::SPACE => {
                if let Some(i) = self.current.get() {
                    self.choose(window, i, true)?;
                }
            }
            k if k == onward => {
                if let Some(i) = self.current.get() {
                    self.open_sub(window, i, true)?;
                }
            }
            k if k == back => {
                if self.parent.is_some() {
                    self.popup.close()?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn type_ahead(&self, window: &Window, c: char) -> Result<()> {
        let labels: Vec<&str> = self.rows.iter().map(Row::label).collect();
        let to = self
            .typed
            .borrow_mut()
            .find(c, &labels, self.current.get(), |k| self.usable(k));
        self.go(window, to)
    }
}

impl Widget for Menu {
    fn node(&self) -> NodeId {
        self.0.popup.surface()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        me.popup.show(tree, scene)?;
        if let Some(s) = &me.scroll {
            s.show(tree, scene)?;
        }
        if let Some(h) = &me.header {
            h.base.show(tree, scene)?;
            let weak = Weak::clone(&me.me);
            let drawing = Drawing::new(
                cx,
                &h.base.root,
                h.base.size(),
                Box::new(move |dc, size| match weak.upgrade() {
                    Some(me) => me.paint_header(dc, size),
                    None => Ok(()),
                }),
            )?;
            *h.drawing.borrow_mut() = Some(drawing);
        }
        for row in &me.rows {
            row.base.show(tree, scene)?;
        }
        me.arrange()?;
        for sub in me.subs() {
            sub.show(tree, scene)?;
        }
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.popup.place(tree)?;
        if let Some(s) = &me.scroll {
            s.place(tree)?;
        }
        if let Some(h) = &me.header {
            h.base.place(tree)?;
        }
        for row in &me.rows {
            row.base.place(tree)?;
        }
        if me.popup.is_open() {
            me.draw_items(tree)?;
        }
        me.arrange()?;
        for sub in me.subs() {
            sub.place(tree)?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        if !me.popup.is_open() {
            return;
        }
        me.popup.interactive(map);
        if let Some(s) = &me.scroll {
            s.interactive(map);
        }
        for row in &me.rows {
            if !row.item.passive() && !row.hidden.get() {
                map.insert(
                    row.node,
                    Interactive {
                        enabled: row.item.enabled,
                        ..row.base.interactive()
                    },
                );
            }
        }
        for sub in me.subs() {
            sub.interactive(map);
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.popup.is_open() {
            return Ok(false);
        }
        for sub in me.subs() {
            if sub.input(window, event)? {
                return Ok(true);
            }
        }
        if me.popup.input(event)? {
            return Ok(true);
        }
        match *event {
            Event::Hover(n, on) => {
                if let Some(i) = me.row(n) {
                    me.hover(window, i, on)?;
                    return Ok(true);
                }
            }
            Event::Press(n, on) => {
                if let Some(i) = me.row(n) {
                    me.rows[i].base.press(on)?;
                    return Ok(true);
                }
            }
            Event::Invoke(n, by) => {
                if let Some(i) = me.row(n) {
                    // The keyboard's is the item that is lit, wherever the
                    // focus is: the pointer may have lit another.
                    let lit = me.current.get().filter(|&c| me.usable(c));
                    let i = lit.filter(|_| by == By::Keyboard).unwrap_or(i);
                    me.choose(window, i, by != By::Pointer)?;
                    return Ok(true);
                }
            }
            Event::ContextMenu(Some(n), _) if me.root().asked.is_set() => {
                if let Some(i) = me.row(n).filter(|&i| me.usable(i)) {
                    let root = me.root();
                    root.popup.close()?;
                    root.asked.call(me.rows[i].item.id);
                    return Ok(true);
                }
            }
            Event::Focus(n, on) => {
                if let Some(i) = me.row(n) {
                    if on {
                        me.set_current(Some(i))?;
                    }
                    return Ok(true);
                }
            }
            Event::Key(at, chord) if me.takes_keys(at) => {
                if me.key(window, chord)? {
                    return Ok(true);
                }
            }
            Event::Char(at, c) if me.list && me.takes_keys(at) => {
                me.type_ahead(window, c)?;
                return Ok(true);
            }
            _ => {}
        }
        match &me.scroll {
            Some(s) => s.input(window, event),
            None => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        if !me.popup.is_open() {
            return;
        }
        let (role, item_role) = if me.list {
            (Role::List, Role::ListItem)
        } else {
            (Role::Menu, Role::MenuItem)
        };
        out.push(Access::new(me.popup.frame(), role, me.name.clone()));
        if let Some(h) = &me.header {
            let mut a = Access::new(h.node, Role::Text, h.title.clone());
            a.description.clone_from(&h.line);
            out.push(a);
        }
        for (i, row) in me.rows.iter().enumerate() {
            if row.item.what == What::Separator || row.hidden.get() {
                continue;
            }
            if row.item.what == What::Heading {
                out.push(Access::new(row.node, Role::Heading, row.item.label.clone()));
                continue;
            }
            let mut a = Access::new(row.node, item_role, row.label().to_owned());
            a.enabled = row.item.enabled;
            if let Some(keys) = &row.item.keys {
                a.description = keys.clone();
            }
            match row.item.what {
                What::Check(_) => {
                    a.checked = Some(if row.checked.get() {
                        Checked::On
                    } else {
                        Checked::Off
                    });
                }
                What::Sub(_) => {
                    a.expanded = Some(row.sub.borrow().as_ref().is_some_and(Menu::is_open));
                }
                _ => {}
            }
            if me.list {
                a.selected = Some(me.chosen.get() == Some(i));
            }
            out.push(a);
        }
        if let Some(s) = &me.scroll {
            s.access(out);
        }
        for sub in me.subs() {
            sub.access(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TypeAhead;

    #[test]
    fn type_ahead_takes_a_prefix_and_goes_round_one_letter() {
        let labels = ["Apple", "Banana", "Blueberry", "Cherry", "berry"];
        let all = |_: usize| true;
        let mut t = TypeAhead::default();
        assert_eq!(t.find('b', &labels, None, all), Some(1), "the first b");
        assert_eq!(
            t.find('l', &labels, Some(1), all),
            Some(2),
            "bl: on from it"
        );
        let mut t = TypeAhead::default();
        assert_eq!(
            t.find('b', &labels, Some(1), all),
            Some(2),
            "b again: the next"
        );
        assert_eq!(t.find('b', &labels, Some(2), all), Some(4), "and the next");
        assert_eq!(
            t.find('b', &labels, Some(4), all),
            Some(1),
            "round from the end"
        );
        let mut t = TypeAhead::default();
        assert_eq!(
            t.find('b', &labels, Some(0), |k| k != 1),
            Some(2),
            "what cannot be chosen is passed over"
        );
        let mut t = TypeAhead::default();
        assert_eq!(t.find('z', &labels, Some(0), all), None);
        let mut t = TypeAhead::default();
        assert_eq!(t.find('A', &labels, Some(3), all), Some(0), "case aside");
    }
}
