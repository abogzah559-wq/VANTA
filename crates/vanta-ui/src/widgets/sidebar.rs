//! The sidebar (`02` §8): the app's mark and name, a search field, the
//! app's pages in groups, and a status line at its foot; [`WIDTH`] wide,
//! or [`RAIL`] with the icons alone.
//!
//! - The header: a button that collapses and expands it, the app's mark
//!   (drawn by the app) and its name, [`HEADER`] high (the title bar's
//!   height, so they line up when the sidebar reaches the window's top).
//! - The search field: a button drawn as a field (the search icon, the
//!   app's prompt, the shortcut's keys at its end, left to right in either
//!   language as a shortcut reads). It, and its shortcut
//!   (Ctrl+K) anywhere in the window, ask the app to open its command
//!   palette ([`Sidebar::on_search`]).
//! - The groups, in a scroll view: an overline (`micro`, `text.secondary`)
//!   over items [`ITEM`] high, an icon and a label each. The chosen item
//!   sits on a pill of `accent.soft` with a bar of the accent [`BAR`] wide
//!   and [`BAR_HEIGHT`] high on its leading edge (Windows 11's navigation
//!   view); the pill travels to the next one chosen with `m.move`, and the
//!   list scrolls to show it when it is out of view. Under the pointer an
//!   item takes a soft fill.
//! - At its foot, a button: a dot in the tone the app gives (its
//!   diagnostics), the app's words for it, and the app's version.
//!
//! Collapsed, it is an icon box and its margins wide: the icons, the
//! search icon and the dot stay where they were (everything is laid out
//! from the start edge), the words are cut at its edge as it narrows, the
//! overlines fade (their rows stay, a gap between the groups), and the
//! pill and the plates narrow with it, all with `m.move`. Collapsed, an
//! item's tooltip shows its label (Windows 11's navigation view does).
//!
//! UI Automation's navigation view: the items are a list of items, the
//! chosen one selected. They are one tab stop; Up and Down move the focus
//! along them, Home and End to the ends, and Enter and Space choose the
//! focused one (the focus moves without choosing, as in Windows).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ANTIALIAS_MODE_ALIASED};
use windows::UI::Composition::{ContainerVisual, SpriteVisual, Visual};
use windows_numerics::{Vector2, Vector3};

use super::button::{Button, IconButton, Variant};
use super::scroll::ScrollView;
use super::status::Tone;
use super::tip::Tips;
use super::{
    centred, input, line, line_height, plate, rect, Access, Base, Context, Drawing, Handler, Look,
    Pin, Plate, Role, Widget, CLEAR,
};
use crate::icon::{draw, Icon};
use crate::input::{By, Chord, Event, Interactive, Key, Mods};
use crate::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree};
use crate::motion::{Animated, Prop, MOVE};
use crate::scene::Scene;
use crate::surface::Paint;
use crate::text::Style;
use crate::tokens::icon::BOX;
use crate::tokens::sidebar::{
    BAR, BAR_HEIGHT, DOT, HEADER, ITEM, MARK, OVERLINE, PAD, RAIL, WIDTH,
};
use crate::tokens::widget::{KEY_CAP, KEY_CAP_PAD};
use crate::tokens::{
    accent_soft, radius, space, Color, BG_BASE, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY,
};
use crate::window::Window;

/// What an item's plates and words are as wide as: the sidebar's width
/// less its margins (cut at the edge when it is narrower).
const FULL: f32 = WIDTH - 2.0 * PAD;

/// Where an item's icon box starts, from the start edge: centred when the
/// item is an icon box wide.
const ICON_AT: f32 = (ITEM - BOX) / 2.0;

/// A page of the app.
pub struct Page<'a> {
    pub icon: Icon,
    pub label: &'a str,
}

/// Pages under an overline (none when `title` is empty).
pub struct Group<'a> {
    pub title: &'a str,
    pub pages: Vec<Page<'a>>,
}

/// The app's words in it.
pub struct Words<'a> {
    /// What assistive technology calls the list of pages.
    pub name: &'a str,
    /// The app's name, next to its mark.
    pub app: &'a str,
    /// The button that collapses it, and the same button collapsed.
    pub collapse: &'a str,
    pub expand: &'a str,
    /// The search field's prompt, and its shortcut's keys ("Ctrl", "K").
    pub search: &'a str,
    pub keys: &'a [&'a str],
    /// The status button's words and the app's version.
    pub status: &'a str,
    pub version: &'a str,
}

/// The sidebar (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct Sidebar(Rc<Inner>);

/// What a strip of the sidebar is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Search,
    Page(usize),
    Status,
}

/// A row the width of the sidebar, cut at its edge: its plate narrows
/// with it, its words are drawn [`FULL`] wide from the start edge.
struct Strip {
    base: Base,
    part: Part,
    plate: RefCell<Option<Plate>>,
    drawing: RefCell<Option<Drawing>>,
}

struct Label {
    node: NodeId,
    root: ContainerVisual,
    text: String,
    drawing: RefCell<Option<Drawing>>,
}

struct Shown {
    /// The pill under the chosen item, and its bar.
    _pill: SpriteVisual,
    moves: Animated,
    _mark: Drawing,
    /// Every node it holds: they spring to the frames a collapse gives
    /// them.
    nodes: Vec<NodeId>,
    /// The groups' overlines: collapsed, they fade (no word is cut short).
    fades: Vec<Animated>,
}

struct Inner {
    cx: Rc<Context>,
    me: Weak<Inner>,
    node: NodeId,
    root: ContainerVisual,
    header: NodeId,
    header_root: ContainerVisual,
    toggle: Button,
    mark_node: NodeId,
    mark_root: ContainerVisual,
    mark: RefCell<Option<Paint>>,
    name: Label,
    view: ScrollView,
    view_name: String,
    /// The scroll view's frame and the list's, from the last layout.
    view_frame: Cell<Rect>,
    /// Whether the chosen item was brought into view once laid out.
    brought: Cell<bool>,
    list: NodeId,
    list_root: ContainerVisual,
    list_frame: Cell<Rect>,
    overlines: Vec<Label>,
    search: Strip,
    pages: Vec<Strip>,
    labels: Vec<(Icon, String)>,
    status: Strip,
    words: (String, String, String, Vec<String>, String),
    state: RefCell<(Tone, String)>,
    selected: Cell<usize>,
    /// The item that takes Tab: the one the arrows went to last.
    current: Cell<usize>,
    collapsed: Cell<bool>,
    tips: RefCell<Option<Tips>>,
    shown: RefCell<Option<Shown>>,
    on_change: Handler<usize>,
    on_search: Handler<()>,
    on_status: Handler<()>,
    on_collapse: Handler<bool>,
}

impl Sidebar {
    /// A sidebar with `groups` of pages, `selected` chosen (counted across
    /// the groups), its mark drawn by `mark` in a square of [`MARK`].
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        words: &Words,
        mark: Paint,
        groups: &[Group],
        selected: usize,
    ) -> Result<Self> {
        let c = cx.ui.compositor();
        let node = tree.add(
            Kind::Stack(Stack::column()),
            Props {
                min: Size::new(WIDTH, 0.0),
                max: Size::new(WIDTH, f32::INFINITY),
                align: Some((Align::Start, Align::Stretch)),
                ..Props::default()
            },
        );

        // The header.
        let header_pad = tree.add(
            Kind::Padding(Insets {
                start: PAD,
                top: (HEADER - ITEM) / 2.0,
                end: PAD,
                bottom: (HEADER - ITEM) / 2.0,
            }),
            Props::default(),
        );
        tree.append(node, header_pad);
        let header = tree.add(
            Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
            Props::default(),
        );
        tree.append(header_pad, header);
        let toggle =
            IconButton::new(cx, tree, Icon::PanelLeft, words.collapse, Variant::Ghost)?.large();
        tree.append(header, toggle.node());
        let mark_node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(MARK, MARK))),
            Props::default(),
        );
        tree.append(header, mark_node);
        let name = Label::new(
            cx,
            tree,
            words.app,
            Style::BODY_STRONG,
            (0.0, line_height(cx, Style::BODY_STRONG)),
        )?;
        tree.append(header, name.node);

        // The search field, 8 under the collapse button (whose plate is
        // 2 above the header's foot), as the pages are 8 under it.
        let search_pad = tree.add(
            Kind::Padding(Insets {
                start: PAD,
                top: space::SCALE[2] - (HEADER - ITEM) / 2.0,
                end: PAD,
                bottom: space::SCALE[1],
            }),
            Props::default(),
        );
        tree.append(node, search_pad);
        let search = Strip::new(cx, tree, Part::Search)?;
        tree.append(search_pad, search.base.node);

        // The pages, a focus ring's reach in from the top of their view
        // (which would cut the first one's ring), the search field's gap
        // the rest.
        let list_pad = tree.add(
            Kind::Padding(Insets {
                start: PAD,
                top: space::SCALE[1],
                end: PAD,
                bottom: space::SCALE[2],
            }),
            Props::default(),
        );
        let list = tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[0])),
            Props::default(),
        );
        tree.append(list_pad, list);
        let mut overlines = Vec::new();
        let mut pages = Vec::new();
        let mut labels = Vec::new();
        for group in groups {
            if !group.title.is_empty() {
                let o = Label::new(cx, tree, group.title, Style::MICRO, (ICON_AT, OVERLINE))?;
                tree.append(list, o.node);
                overlines.push(o);
            }
            for page in &group.pages {
                let strip = Strip::new(cx, tree, Part::Page(pages.len()))?;
                tree.append(list, strip.base.node);
                pages.push(strip);
                labels.push((page.icon, page.label.to_owned()));
            }
        }
        let view = ScrollView::new(cx, tree, list_pad, words.name)?;
        tree.set_props(view.node(), Props::flex(1.0));
        tree.append(node, view.node());

        // Its foot.
        let status_pad = tree.add(
            Kind::Padding(Insets {
                start: PAD,
                top: space::SCALE[2],
                end: PAD,
                bottom: space::SCALE[3],
            }),
            Props::default(),
        );
        tree.append(node, status_pad);
        let status = Strip::new(cx, tree, Part::Status)?;
        tree.append(status_pad, status.base.node);

        let selected = selected.min(pages.len().saturating_sub(1));
        let (root, header_root, mark_root, list_root) = (
            c.CreateContainerVisual()?,
            c.CreateContainerVisual()?,
            c.CreateContainerVisual()?,
            c.CreateContainerVisual()?,
        );
        let inner = Rc::new_cyclic(|me| Inner {
            cx: Rc::clone(cx),
            me: Weak::clone(me),
            node,
            root,
            header,
            header_root,
            toggle,
            mark_node,
            mark_root,
            mark: RefCell::new(Some(mark)),
            name,
            view,
            view_name: words.name.to_owned(),
            view_frame: Cell::default(),
            brought: Cell::new(false),
            list,
            list_root,
            list_frame: Cell::default(),
            overlines,
            search,
            pages,
            labels,
            status,
            words: (
                words.collapse.to_owned(),
                words.expand.to_owned(),
                words.search.to_owned(),
                words.keys.iter().map(|k| (*k).to_owned()).collect(),
                words.version.to_owned(),
            ),
            state: RefCell::new((Tone::Ok, words.status.to_owned())),
            selected: Cell::new(selected),
            current: Cell::new(selected),
            collapsed: Cell::new(false),
            tips: RefCell::default(),
            shown: RefCell::default(),
            on_change: Handler::default(),
            on_search: Handler::default(),
            on_status: Handler::default(),
            on_collapse: Handler::default(),
        });
        let weak = Rc::downgrade(&inner);
        inner.toggle.on_invoke(move || {
            if let Some(me) = weak.upgrade() {
                let on = !me.collapsed.get();
                if me.set_collapsed(on).is_ok() {
                    me.on_collapse.call(on);
                }
            }
        });
        Ok(Self(inner))
    }

    pub fn selected(&self) -> usize {
        self.0.selected.get()
    }

    /// Chooses page `i` (the app's doing: no change is reported).
    pub fn select(&self, i: usize) -> Result<()> {
        self.0.choose(i, false)
    }

    /// Runs `f` when the user chooses another page.
    pub fn on_change(&self, f: impl Fn(usize) + 'static) {
        self.0.on_change.set(f);
    }

    /// Runs `f` when the user asks to search: the field, or Ctrl+K.
    pub fn on_search(&self, f: impl Fn() + 'static) {
        self.0.on_search.set(move |()| f());
    }

    /// Runs `f` when the user invokes the status button.
    pub fn on_status(&self, f: impl Fn() + 'static) {
        self.0.on_status.set(move |()| f());
    }

    /// Runs `f` when the user collapses (true) or expands it.
    pub fn on_collapse(&self, f: impl Fn(bool) + 'static) {
        self.0.on_collapse.set(f);
    }

    pub fn collapsed(&self) -> bool {
        self.0.collapsed.get()
    }

    /// Collapses or expands it, with `m.move` (the app's doing: not
    /// reported).
    pub fn set_collapsed(&self, on: bool) -> Result<()> {
        self.0.set_collapsed(on)
    }

    /// The status dot's tone and the words beside it.
    pub fn set_status(&self, tone: Tone, words: &str) -> Result<()> {
        *self.0.state.borrow_mut() = (tone, words.to_owned());
        if let Some(d) = self.0.status.drawing.borrow().as_ref() {
            d.repaint()?;
        }
        self.0.note_tips()
    }

    /// Shows tooltips in `tips`: the toggle's name, and while it is
    /// collapsed what the words it cuts said.
    pub fn use_tips(&self, tips: &Tips) -> Result<()> {
        *self.0.tips.borrow_mut() = Some(tips.clone());
        self.0.note_tips()
    }

    /// The pages' nodes, in order.
    pub fn items(&self) -> Vec<NodeId> {
        self.0.pages.iter().map(|p| p.base.node).collect()
    }

    pub fn toggle(&self) -> &Button {
        &self.0.toggle
    }

    pub fn search_node(&self) -> NodeId {
        self.0.search.base.node
    }

    pub fn status_node(&self) -> NodeId {
        self.0.status.base.node
    }

    /// The pill's frame in the list (DIPs), where it is going.
    pub fn indicator(&self) -> Option<(f32, f32, f32, f32)> {
        let shown = self.0.shown.borrow();
        let s = shown.as_ref()?;
        let o = s.moves.target(Prop::Offset);
        let z = s.moves.target(Prop::Size);
        Some((o[0], o[1], z[0], z[1]))
    }
}

impl Label {
    /// A line of `text` in `style`, `indent` DIPs from the start edge, in
    /// a leaf as wide as they are and `high` DIPs high.
    fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        text: &str,
        style: Style,
        (indent, high): (f32, f32),
    ) -> Result<Self> {
        let w = (cx.measure(text, style) + indent + 1.0).ceil();
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(w, high))),
            Props::default(),
        );
        Ok(Self {
            node,
            root: cx.ui.compositor().CreateContainerVisual()?,
            text: text.to_owned(),
            drawing: RefCell::default(),
        })
    }

    /// Shown with its words drawn in `style` and `colour`, their middle
    /// `y` DIPs down, `x` from the start edge.
    fn show(
        &self,
        cx: &Rc<Context>,
        tree: &Tree,
        scene: &mut Scene,
        style: Style,
        colour: Color,
        (x, y): (f32, f32),
    ) -> Result<()> {
        scene.show(tree, self.node, &self.root)?;
        let r = tree.frame(self.node);
        let text = self.text.clone();
        let paint = Rc::clone(cx);
        *self.drawing.borrow_mut() = Some(Drawing::new(
            cx,
            &self.root,
            (r.w, r.h),
            Box::new(move |dc, s| {
                line(&paint, dc, &text, style, colour, x, y, s.Width - x, s.Width)
            }),
        )?);
        Ok(())
    }
}

impl Strip {
    fn new(cx: &Rc<Context>, tree: &mut Tree, part: Part) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(0.0, ITEM))),
            Props::aligned(Align::Stretch, Align::Start),
        );
        Ok(Self {
            base: Base::new(cx, node, radius::SM)?,
            part,
            plate: RefCell::default(),
            drawing: RefCell::default(),
        })
    }
}

impl Inner {
    fn strips(&self) -> impl Iterator<Item = &Strip> {
        std::iter::once(&self.search)
            .chain(self.pages.iter())
            .chain(std::iter::once(&self.status))
    }

    fn strip(&self, part: Part) -> &Strip {
        match part {
            Part::Search => &self.search,
            Part::Page(i) => &self.pages[i],
            Part::Status => &self.status,
        }
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let cx = Rc::clone(&self.cx);
        let c = cx.ui.compositor();
        scene.show(tree, self.node, &self.root)?;
        scene.show(tree, self.header, &self.header_root)?;
        // Collapsed, the mark and the name are cut at the header's edge.
        self.header_root.SetClip(&c.CreateInsetClip()?)?;
        self.toggle.show(tree, scene)?;
        scene.show(tree, self.mark_node, &self.mark_root)?;
        let mark = match self.mark.borrow_mut().take() {
            Some(paint) => paint,
            None => Box::new(|_: &ID2D1DeviceContext, _| Ok(())),
        };
        let mark = Drawing::new(&cx, &self.mark_root, (MARK, MARK), mark)?;
        let body = line_height(&cx, Style::BODY_STRONG);
        self.name.show(
            &cx,
            tree,
            scene,
            Style::BODY_STRONG,
            cx.colour(TEXT_PRIMARY),
            (0.0, body / 2.0),
        )?;

        self.strip_show(&self.search, tree, scene)?;
        self.view.show(tree, scene)?;
        scene.show(tree, self.list, &self.list_root)?;
        // The pill, under the items.
        let soft = accent_soft(cx.accent, cx.theme);
        let pill = c.CreateSpriteVisual()?;
        pill.SetBrush(&cx.plate(Look::new(radius::SM, soft, None).flat(), false)?)?;
        self.list_root.Children()?.InsertAtBottom(&pill)?;
        let bar = cx.sprite(
            &pill.cast()?,
            &cx.plate(Look::new(BAR / 2.0, cx.accent, None).flat(), false)?,
            (BAR, BAR_HEIGHT),
        )?;
        let y = (ITEM - BAR_HEIGHT) / 2.0;
        bar.SetOffset(Vector3 {
            X: 0.0,
            Y: y,
            Z: 0.0,
        })?;
        if cx.rtl() {
            // On the leading edge as the pill narrows.
            end_anchored(&cx, &bar.cast()?, &pill.cast()?, BAR)?;
        }
        let micro = line_height(&cx, Style::MICRO);
        for o in &self.overlines {
            o.show(
                &cx,
                tree,
                scene,
                Style::MICRO,
                cx.colour(TEXT_SECONDARY),
                (ICON_AT, OVERLINE - space::SCALE[1] - micro / 2.0),
            )?;
        }
        for p in &self.pages {
            self.strip_show(p, tree, scene)?;
        }
        self.strip_show(&self.status, tree, scene)?;

        let shown = if self.collapsed.get() { 0.0 } else { 1.0 };
        let mut fades = Vec::new();
        for o in &self.overlines {
            if let Some(d) = o.drawing.borrow().as_ref() {
                let fade = Animated::new(cx.motion(), &d.visual().cast()?)?;
                fade.opacity(shown, None)?;
                fades.push(fade);
            }
        }
        let mut nodes = Vec::new();
        let mut stack = vec![self.node];
        while let Some(n) = stack.pop() {
            nodes.push(n);
            stack.extend_from_slice(tree.children(n));
        }
        self.frames(tree);
        *self.shown.borrow_mut() = Some(Shown {
            moves: Animated::new(cx.motion(), &pill.cast()?)?,
            _pill: pill,
            _mark: mark,
            nodes,
            fades,
        });
        // Built again, it is not laid out until something changes: the
        // chosen item is brought into view now.
        self.bring(self.selected.get(), false);
        self.move_pill(false)
    }

    fn strip_show(&self, strip: &Strip, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let cx = Rc::clone(&self.cx);
        strip.base.show(tree, scene)?;
        // Its words are cut at its edge as it narrows.
        strip
            .base
            .root
            .SetClip(&cx.ui.compositor().CreateInsetClip()?)?;
        let look = match strip.part {
            Part::Search => input(&cx, radius::SM, true),
            _ => Look::new(radius::SM, CLEAR, None).flat(),
        };
        *strip.plate.borrow_mut() = Some(Plate::new(&cx, &strip.base.root, look)?);
        let me = Weak::clone(&self.me);
        let part = strip.part;
        let drawing = Drawing::new(
            &cx,
            &strip.base.root,
            (FULL, ITEM),
            Box::new(move |dc, s| match me.upgrade() {
                Some(me) => me.paint(part, dc, s),
                None => Ok(()),
            }),
        )?;
        if cx.rtl() {
            end_anchored(
                &cx,
                &drawing.visual().cast()?,
                &strip.base.root.cast()?,
                FULL,
            )?;
        }
        *strip.drawing.borrow_mut() = Some(drawing);
        Ok(())
    }

    /// Draws strip `part`: [`FULL`] wide, from the start edge.
    fn paint(
        &self,
        part: Part,
        dc: &ID2D1DeviceContext,
        s: windows::Foundation::Size,
    ) -> Result<()> {
        let cx = &self.cx;
        let strip = self.strip(part);
        let w = s.Width;
        let mid = s.Height / 2.0;
        let icon = |icon: Icon, colour| {
            draw(
                dc,
                icon,
                (cx.snap(cx.x(ICON_AT, BOX, w)), cx.snap(mid - BOX / 2.0)),
                BOX,
                colour,
                cx.direction,
            )
        };
        // Collapsed, the words are cut where the icon's box ends: no stroke
        // of a glyph that reaches past its start shows beside the icon.
        let words = |f: &dyn Fn() -> Result<()>| -> Result<()> {
            if !self.collapsed.get() {
                return f();
            }
            // SAFETY: a clip on this drawing's own device context, popped
            // below.
            unsafe {
                dc.PushAxisAlignedClip(
                    &rect(cx.x(ITEM, w - ITEM, w), 0.0, w - ITEM, s.Height),
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
            let drawn = f();
            // SAFETY: pops the clip pushed above.
            unsafe { dc.PopAxisAlignedClip() };
            drawn
        };
        let room = w - ITEM - ICON_AT;
        match part {
            Part::Search => {
                icon(Icon::Search, cx.colour(TEXT_SECONDARY))?;
                words(&|| self.search_words(dc, w, mid, room))
            }
            Part::Page(i) => {
                let (glyph, label) = &self.labels[i];
                let colour = if i == self.selected.get() || strip.base.hovered() {
                    cx.colour(TEXT_PRIMARY)
                } else {
                    cx.colour(TEXT_SECONDARY)
                };
                icon(*glyph, colour)?;
                words(&|| line(cx, dc, label, Style::BODY, colour, ITEM, mid, room, w))
            }
            Part::Status => {
                let state = self.state.borrow();
                let (tone, said) = (&state.0, &state.1);
                let x = cx.x((ITEM - DOT) / 2.0, DOT, w);
                let dot = tone.colour(cx).unwrap_or(cx.colour(TEXT_TERTIARY));
                plate(
                    dc,
                    rect(x, mid - DOT / 2.0, DOT, DOT),
                    [DOT / 2.0; 4],
                    dot,
                    None,
                )?;
                words(&|| {
                    let (_, _, _, _, version) = &self.words;
                    let vw = cx.measure(version, Style::CAPTION).ceil() + 1.0;
                    line(
                        cx,
                        dc,
                        version,
                        Style::CAPTION,
                        cx.colour(TEXT_SECONDARY),
                        w - ICON_AT - vw,
                        mid,
                        vw,
                        w,
                    )?;
                    line(
                        cx,
                        dc,
                        said,
                        Style::BODY,
                        cx.colour(TEXT_SECONDARY),
                        ITEM,
                        mid,
                        (room - vw - space::SCALE[2]).max(0.0),
                        w,
                    )
                })
            }
        }
    }

    /// The search field's words: its prompt, and the shortcut's keys at its
    /// end as key caps are drawn, left to right in either language as a
    /// shortcut reads.
    fn search_words(&self, dc: &ID2D1DeviceContext, w: f32, mid: f32, room: f32) -> Result<()> {
        let cx = &self.cx;
        let (_, _, _, keys, _) = &self.words;
        let gap = space::SCALE[0];
        let widths: Vec<f32> = keys
            .iter()
            .map(|k| {
                (cx.measure(k, Style::MICRO) + 2.0 * KEY_CAP_PAD)
                    .max(KEY_CAP)
                    .ceil()
            })
            .collect();
        let all = widths.iter().sum::<f32>() + gap * widths.len().saturating_sub(1) as f32;
        let mut x = cx.x(w - ICON_AT - all, all, w);
        for (k, kw) in keys.iter().zip(&widths) {
            let r = rect(x, mid - KEY_CAP / 2.0, *kw, KEY_CAP);
            plate(dc, r, [radius::XS; 4], cx.colour(TEXT_SECONDARY), None)?;
            centred(
                cx,
                dc,
                k,
                Style::MICRO,
                cx.colour(BG_BASE),
                (x + kw / 2.0, mid),
            )?;
            x += kw + gap;
        }
        let (_, _, prompt, _, _) = &self.words;
        line(
            cx,
            dc,
            prompt,
            Style::BODY,
            cx.colour(TEXT_SECONDARY),
            ITEM,
            mid,
            (room - all - gap).max(0.0),
            w,
        )
    }

    /// Takes the scroll view's and the list's frames.
    fn frames(&self, tree: &Tree) {
        self.view_frame.set(tree.absolute(self.view.node()));
        self.list_frame.set(tree.absolute(self.list));
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.frames(tree);
        self.toggle.place(tree)?;
        self.view.place(tree)?;
        for s in self.strips() {
            s.base.place(tree)?;
        }
        // Chosen before it was laid out (a window that opens on a page
        // far down): in view at once.
        if !self.brought.replace(true) {
            self.bring(self.selected.get(), false);
        }
        self.move_pill(true)
    }

    /// The pill to the chosen item's frame, with `m.move` when `animate`.
    fn move_pill(&self, animate: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let (Some(s), Some(item)) = (shown.as_ref(), self.pages.get(self.selected.get())) else {
            return Ok(());
        };
        let list = self.list_frame.get();
        let r = item.base.frame();
        let spring = animate.then_some(MOVE);
        s.moves.offset(
            Vector3 {
                X: r.x - list.x,
                Y: r.y - list.y,
                Z: 0.0,
            },
            spring,
        )?;
        s.moves.size(Vector2 { X: r.w, Y: r.h }, spring)
    }

    fn choose(&self, i: usize, report: bool) -> Result<()> {
        if i >= self.pages.len() {
            return Ok(());
        }
        let before = self.selected.replace(i);
        self.current.set(i);
        if before == i {
            return Ok(());
        }
        for k in [before, i] {
            let p = &self.pages[k];
            if let Some(plate) = p.plate.borrow().as_ref() {
                plate.hover(p.base.hovered() && k != i, true)?;
            }
            if let Some(d) = p.drawing.borrow().as_ref() {
                d.repaint()?;
            }
        }
        self.move_pill(true)?;
        self.bring(i, true);
        self.cx.remap();
        if report {
            self.on_change.call(i);
        }
        Ok(())
    }

    fn set_collapsed(&self, on: bool) -> Result<()> {
        if self.collapsed.replace(on) == on {
            return Ok(());
        }
        let (collapse, expand, _, _, _) = &self.words;
        let name = if on { expand } else { collapse };
        self.toggle.set_label(name)?;
        self.toggle.set_description(name);
        let nodes = match self.shown.borrow().as_ref() {
            Some(s) => {
                for fade in &s.fades {
                    fade.opacity(if on { 0.0 } else { 1.0 }, Some(MOVE))?;
                }
                s.nodes.clone()
            }
            None => Vec::new(),
        };
        // Their words are cut where the icons end while it is collapsed.
        for strip in self.strips() {
            if let Some(d) = strip.drawing.borrow().as_ref() {
                d.repaint()?;
            }
        }
        let motion = Rc::clone(self.cx.motion());
        let node = self.node;
        let width = if on { RAIL } else { WIDTH };
        self.cx.change_scene(move |tree, scene| {
            for n in nodes {
                scene.spring_once(n, &motion, MOVE)?;
            }
            let props = tree.props(node);
            tree.set_props(
                node,
                Props {
                    min: Size::new(width, props.min.h),
                    max: Size::new(width, props.max.h),
                    ..props
                },
            );
            Ok(())
        });
        self.note_tips()
    }

    /// The tooltips: the toggle's name; collapsed, the words it cuts.
    fn note_tips(&self) -> Result<()> {
        let tips = self.tips.borrow();
        let Some(tips) = tips.as_ref() else {
            return Ok(());
        };
        tips.add(self.toggle.node(), &self.toggle.label());
        let on = self.collapsed.get();
        let (_, _, prompt, _, _) = &self.words;
        let status = self.state.borrow().1.clone();
        let notes = std::iter::once((self.search.base.node, prompt.clone()))
            .chain(
                self.pages
                    .iter()
                    .zip(&self.labels)
                    .map(|(p, (_, l))| (p.base.node, l.clone())),
            )
            .chain(std::iter::once((self.status.base.node, status)));
        for (node, words) in notes {
            if on {
                tips.add(node, &words);
            } else {
                tips.remove(node)?;
            }
        }
        Ok(())
    }

    /// Brings item `i` into the scroll view's frame, smoothly when
    /// `animate`.
    fn bring(&self, i: usize, animate: bool) {
        let Some(p) = self.pages.get(i) else {
            return;
        };
        let r = p.base.frame();
        let view = self.view_frame.get();
        let state = self.view.state();
        let y = state.offset.1;
        let to = if r.y < view.y {
            y - (view.y - r.y)
        } else if r.y + r.h > view.y + view.h {
            y + (r.y + r.h - view.y - view.h)
        } else {
            return;
        };
        self.view.scroll_to((0.0, to.max(0.0)), animate);
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        self.toggle.interactive(map);
        self.view.interactive(map);
        let current = self.current.get();
        for s in self.strips() {
            let focusable = match s.part {
                Part::Page(i) => i == current,
                _ => true,
            };
            map.insert(
                s.base.node,
                Interactive {
                    focusable,
                    ..s.base.interactive()
                },
            );
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        if let Event::Key(_, chord) = *event {
            if chord == Chord::new(Mods::CTRL, Key::of('K')) {
                self.on_search.call(());
                return Ok(true);
            }
        }
        // The arrows walk the pages before the view would scroll by them.
        if let Event::Key(Some(n), chord) = *event {
            if let Some(i) = self.pages.iter().position(|p| p.base.node == n) {
                if chord.mods == Mods::NONE {
                    let last = self.pages.len() - 1;
                    let to = match chord.key {
                        Key::UP => Some(i.saturating_sub(1)),
                        Key::DOWN => Some((i + 1).min(last)),
                        Key::HOME => Some(0),
                        Key::END => Some(last),
                        _ => None,
                    };
                    if let Some(to) = to {
                        if to != i {
                            self.current.set(to);
                            self.cx.remap();
                            window.focus(Some(self.pages[to].base.node), Some(true));
                            self.bring(to, true);
                        }
                        return Ok(true);
                    }
                }
            }
        }
        if self.toggle.input(window, event)? || self.view.input(window, event)? {
            return Ok(true);
        }
        let node = match *event {
            Event::Hover(n, _)
            | Event::Press(n, _)
            | Event::Invoke(n, _)
            | Event::Key(Some(n), _) => n,
            _ => return Ok(false),
        };
        let Some(strip) = self.strips().find(|s| s.base.node == node) else {
            return Ok(false);
        };
        let chosen = |s: &Strip| matches!(s.part, Part::Page(i) if i == self.selected.get());
        let hover = |on: bool| -> Result<()> {
            if let Some(p) = strip.plate.borrow().as_ref() {
                p.hover(on && !chosen(strip), true)?;
            }
            if let Some(d) = strip.drawing.borrow().as_ref() {
                d.repaint()?;
            }
            Ok(())
        };
        if strip.base.pointer(event, hover)? {
            return Ok(true);
        }
        match (event, strip.part) {
            (Event::Invoke(..), Part::Search) => self.on_search.call(()),
            (Event::Invoke(..), Part::Status) => self.on_status.call(()),
            (&Event::Invoke(_, by), Part::Page(i)) => {
                self.choose(i, true)?;
                if by == By::Pointer {
                    window.focus(Some(node), Some(false));
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        self.toggle.access(out);
        let (_, _, prompt, keys, version) = &self.words;
        out.push(Access {
            description: keys.join("+"),
            ..Access::new(self.search.base.node, Role::Button, prompt.clone())
        });
        self.view.access(out);
        out.push(Access::new(self.list, Role::List, self.view_name.clone()));
        let selected = self.selected.get();
        for (i, (p, (_, label))) in self.pages.iter().zip(&self.labels).enumerate() {
            out.push(Access {
                selected: Some(i == selected),
                ..Access::new(p.base.node, Role::ListItem, label.clone())
            });
        }
        out.push(Access {
            description: version.clone(),
            ..Access::new(
                self.status.base.node,
                Role::Button,
                self.state.borrow().1.clone(),
            )
        });
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        for s in self.strips() {
            if s.base.set_pin(pin)? {
                let on = s.base.hovered()
                    && !matches!(s.part, Part::Page(i) if i == self.selected.get());
                if let Some(p) = s.plate.borrow().as_ref() {
                    p.hover(on, false)?;
                }
                if let Some(d) = s.drawing.borrow().as_ref() {
                    d.repaint()?;
                }
            }
        }
        Ok(())
    }
}

/// `sprite`'s offset follows `host`'s width so that its end edge stays on
/// `host`'s, `width` DIPs from its start (right to left: the start edge is
/// on the right, and a narrowing host keeps it there).
fn end_anchored(cx: &Context, sprite: &Visual, host: &Visual, width: f32) -> Result<()> {
    let host = host.cast()?;
    let follow = cx
        .motion()
        .expression(&format!("host.Size.X - {width}"), &[("host", &host)])?;
    sprite.StartAnimation(&HSTRING::from("Offset.X"), &follow)
}

impl Widget for Sidebar {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        self.0.show(tree, scene)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.place(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        self.0.interactive(map)
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        self.0.input(window, event)
    }

    fn access(&self, out: &mut Vec<Access>) {
        self.0.access(out)
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.0.pin(pin)
    }
}
