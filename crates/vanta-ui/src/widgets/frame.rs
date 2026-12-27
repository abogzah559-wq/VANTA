//! Frames (`02` §7): [`Card`], [`Tile`] (a card pressed as a button, a
//! soft light following the pointer over it), [`SettingRow`] (icon, title, caption and a
//! control at its end; the whole row is the pointer's target),
//! [`SettingGroup`] (a card of rows, hairlines between them from the titles),
//! [`Disclosure`] (a title that shows or hides what it holds) and
//! [`EmptyState`] (an icon, one sentence, one action).
//!
//! WAI-ARIA: a row's control takes the focus, not the row (a row that
//! leads somewhere is a button); a disclosure's title is a button that is
//! expanded or not. A tile is a button, its content its name and
//! description; the one chosen of its kind is selected.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use windows::core::{Interface, Result, HSTRING};
use windows::UI::Composition::{CompositionAnimation, ContainerVisual, SpriteVisual};
use windows_numerics::Vector3;

use super::button::{Button, Variant};
use super::choice::Toggle;
use super::field::{Note, NoteLine};
use super::picture::Picture;
use super::{
    line, line_height, muted, neutral, v2, v3, Access, Base, Context, Drawing, Handler, Look, Pin,
    Plate, Role, Widget, CLEAR,
};
use crate::icon::Icon;
use crate::input::{By, Event, Interactive};
use crate::layout::{
    Align, Grid, GridCell, Insets, Kind, Leaf, NodeId, Props, Size, Stack, Track, Tree,
};
use crate::micro::Glare;
use crate::motion::SNAP;
use crate::scene::Scene;
use crate::text::Style;
use crate::tokens::icon::BOX;
use crate::tokens::motion::{POP, REDUCED_FADE};
use crate::tokens::widget::{DIVIDER_INSET, EMPTY_WELL, ROW_ONE_LINE, ROW_PAD, ROW_TWO_LINES};
use crate::tokens::{
    radius, space, Color, BG_INSET, BG_RAISED, LINE_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::window::Window;

/// A card's look (`02` §4): `bg.raised`, edged with `line.subtle`, corners
/// `r.lg`.
pub(super) fn card(cx: &Context) -> Look {
    card_with(cx, radius::LG)
}

/// A card's look with corners `corner`.
fn card_with(cx: &Context, corner: f32) -> Look {
    Look::new(corner, cx.colour(BG_RAISED), Some(cx.colour(LINE_SUBTLE)))
}

// ------------------------------------------------------------------ Card

/// A card: what it holds, 20 DIP in from its edge (`02` §4).
#[derive(Clone)]
pub struct Card(Rc<CardInner>);

struct CardInner {
    cx: Rc<Context>,
    node: NodeId,
    content: NodeId,
    root: ContainerVisual,
}

impl Card {
    /// A card whose content is a column with `gap` between its children.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, gap: f32) -> Result<Self> {
        let node = tree.add(
            Kind::Padding(Insets::all(space::CARD_PADDING)),
            Props::default(),
        );
        let content = tree.add(Kind::Stack(Stack::column().gap(gap)), Props::flex(1.0));
        tree.append(node, content);
        Ok(Self(Rc::new(CardInner {
            cx: Rc::clone(cx),
            node,
            content,
            root: cx.ui.compositor().CreateContainerVisual()?,
        })))
    }

    /// Where its children go.
    pub fn content(&self) -> NodeId {
        self.0.content
    }
}

impl Widget for Card {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        scene.show(tree, me.node, &me.root)?;
        me.cx.layer(&me.root, &me.cx.plate(card(&me.cx), false)?)?;
        Ok(())
    }

    fn place(&self, _tree: &Tree) -> Result<()> {
        Ok(())
    }
}

// ------------------------------------------------------------------ Tile

/// A card that is a button (a kit's, `04` S7): what it holds 20 DIP in
/// from its edge (`02` §4), the whole card the pointer's target. Hovered,
/// its plate lifts and a soft light follows the pointer over it
/// ([`crate::micro::Glare`]); pressed, it shrinks (`02` §5); the one
/// chosen of its kind is edged with the accent, 2 DIP.
#[derive(Clone)]
pub struct Tile(Rc<TileInner>);

struct TileInner {
    base: Base,
    content: NodeId,
    name: RefCell<String>,
    description: RefCell<String>,
    chosen: Cell<bool>,
    /// Its corners' radius.
    corner: Cell<f32>,
    shown: RefCell<Option<TileShown>>,
    on_invoke: Handler<()>,
    on_pointer: Handler<Option<(f32, f32)>>,
}

struct TileShown {
    plate: Plate,
    ring: SpriteVisual,
    /// The ring was made for this size.
    ringed: (f32, f32),
    glare: Glare,
}

impl Tile {
    /// A tile named `name` whose content is a column with `gap` between
    /// its children.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str, gap: f32) -> Result<Self> {
        let node = tree.add(
            Kind::Padding(Insets::all(space::CARD_PADDING)),
            Props::default(),
        );
        let content = tree.add(Kind::Stack(Stack::column().gap(gap)), Props::flex(1.0));
        tree.append(node, content);
        Ok(Self(Rc::new(TileInner {
            base: Base::new(cx, node, radius::LG)?,
            content,
            name: RefCell::new(name.to_owned()),
            description: RefCell::default(),
            chosen: Cell::new(false),
            corner: Cell::new(radius::LG),
            shown: RefCell::default(),
            on_invoke: Handler::default(),
            on_pointer: Handler::default(),
        })))
    }

    /// Its corners `corner` in radius, not a card's: a small tile. Before
    /// it is shown.
    pub fn rounded(self, corner: f32) -> Self {
        self.0.corner.set(corner);
        self.0.base.radius.set(corner);
        self
    }

    /// Where its children go.
    pub fn content(&self) -> NodeId {
        self.0.content
    }

    /// What it says beside its name (read with it).
    pub fn describe(self, text: &str) -> Self {
        *self.0.description.borrow_mut() = text.to_owned();
        self
    }

    /// What it holds stands `by` DIP in from its edge, not a card's 20: a
    /// small tile, as a grid's cell.
    pub fn inset(self, tree: &mut Tree, by: f32) -> Self {
        tree.set_kind(self.0.base.node, Kind::Padding(Insets::all(by)));
        self
    }

    /// Its name from now on (a virtual grid's cell filled again).
    pub fn set_name(&self, name: &str) {
        *self.0.name.borrow_mut() = name.to_owned();
    }

    /// What it says beside its name from now on.
    pub fn set_description(&self, text: &str) {
        *self.0.description.borrow_mut() = text.to_owned();
    }

    /// Runs `f` when it is invoked: pressed, or Enter or Space with the
    /// focus.
    pub fn on_invoke(&self, f: impl Fn() + 'static) {
        self.0.on_invoke.set(move |()| f());
    }

    /// `f` is told where the pointer is over it (DIPs from its top left)
    /// as it moves, and `None` when it leaves: a video's tile shows the
    /// moment under the pointer.
    pub fn on_pointer(&self, f: impl Fn(Option<(f32, f32)>) + 'static) {
        self.0.on_pointer.set(f);
    }

    pub fn chosen(&self) -> bool {
        self.0.chosen.get()
    }

    /// The one chosen of its kind, or not.
    pub fn set_chosen(&self, on: bool) -> Result<()> {
        if self.0.chosen.replace(on) != on {
            if let Some(s) = self.0.shown.borrow().as_ref() {
                s.ring.SetIsVisible(on)?;
            }
        }
        Ok(())
    }

    /// Whether its light shows (tests).
    pub fn glare_shown(&self) -> bool {
        self.0.base.hovered()
    }

    /// Whether it can be invoked: a disabled one is read as unavailable,
    /// takes no focus and does nothing (what it holds says why, greyed).
    pub fn set_enabled(&self, on: bool) -> Result<()> {
        let me = &self.0;
        if me.base.set_enabled(on)? && !on {
            if let Some(s) = me.shown.borrow().as_ref() {
                s.plate.hover(false, true)?;
                s.glare.hover(false)?;
            }
        }
        Ok(())
    }

    pub fn enabled(&self) -> bool {
        self.0.base.enabled()
    }
}

/// How thick a chosen tile's edge is, DIP.
const CHOSEN_EDGE: f32 = 2.0;

impl TileInner {
    /// The accent ring of a chosen tile, inside its edge.
    fn ring(&self, size: (f32, f32)) -> Result<SpriteVisual> {
        let cx = &self.base.cx;
        let c = cx.ui.compositor();
        let shape = c.CreateShapeVisual()?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        let half = CHOSEN_EDGE / 2.0;
        geometry.SetOffset(v2(half, half))?;
        geometry.SetSize(v2(
            (size.0 - CHOSEN_EDGE).max(0.0),
            (size.1 - CHOSEN_EDGE).max(0.0),
        ))?;
        let r = self.corner.get() - half;
        geometry.SetCornerRadius(v2(r, r))?;
        let line = c.CreateSpriteShapeWithGeometry(&geometry)?;
        line.SetStrokeBrush(&c.CreateColorBrushWithColor(crate::surface::ui_color(cx.accent))?)?;
        line.SetStrokeThickness(CHOSEN_EDGE)?;
        shape.Shapes()?.Append(&line)?;
        shape.SetSize(v2(size.0, size.1))?;
        // A sprite holding the shape, so it hides and shows as one.
        let holder = c.CreateSpriteVisual()?;
        holder.SetSize(v2(size.0, size.1))?;
        holder.Children()?.InsertAtTop(&shape)?;
        holder.SetIsVisible(self.chosen.get())?;
        Ok(holder)
    }
}

impl Widget for Tile {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        // Its plate under what it holds, the light and the ring over it.
        let plate = Plate::new(&cx, &me.base.root, card_with(&cx, me.corner.get()))?;
        let holds = cx.container(&me.base.root)?;
        scene.show_holding(tree, me.base.node, &me.base.root, &holds)?;
        let at = me.base.place(tree)?;
        let glare = Glare::new(&cx.ui, v2(at.w, at.h), me.corner.get(), cx.scale)?;
        me.base.root.Children()?.InsertAtTop(glare.visual())?;
        let ring = me.ring((at.w, at.h))?;
        me.base.root.Children()?.InsertAtTop(&ring)?;
        *me.shown.borrow_mut() = Some(TileShown {
            plate,
            ring,
            ringed: (at.w, at.h),
            glare,
        });
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        let at = me.base.place(tree)?;
        let mut shown = me.shown.borrow_mut();
        if let Some(s) = shown.as_mut() {
            if s.ringed == (at.w, at.h) {
                return Ok(());
            }
            s.ringed = (at.w, at.h);
            s.glare.set_size(v2(at.w, at.h))?;
            let ring = me.ring((at.w, at.h))?;
            me.base.root.Children()?.InsertAbove(&ring, &s.ring)?;
            me.base.root.Children()?.Remove(&s.ring)?;
            s.ring = ring;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        map.insert(
            me.base.node,
            Interactive {
                focusable: me.base.enabled(),
                follows_pointer: true,
                ..me.base.interactive()
            },
        );
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.base.enabled() {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(s) = me.shown.borrow().as_ref() {
                s.plate.hover(on, true)?;
                s.glare.hover(on)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            if matches!(event, Event::Hover(_, false)) {
                me.on_pointer.call(None);
            }
            return Ok(true);
        }
        match *event {
            Event::Pointer(n, (x, y)) if n == me.base.node => {
                let at = me.base.local((x, y));
                if let Some(s) = me.shown.borrow().as_ref() {
                    s.glare.follow(at)?;
                }
                me.on_pointer.call(Some(at));
                Ok(true)
            }
            Event::Invoke(n, _) if n == me.base.node => {
                me.on_invoke.call(());
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::Button, me.name.borrow().clone());
        a.description = me.description.borrow().clone();
        a.enabled = me.base.enabled();
        a.selected = Some(me.chosen.get());
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.plate.hover(me.base.hovered(), false)?;
        }
        Ok(())
    }
}

// ------------------------------------------------------------ SettingRow

/// What a row has at its end.
pub enum Trailing {
    Nothing,
    /// A switch: pressing the row anywhere turns it over.
    Toggle(Toggle),
    /// Any other control, which the app shows with the row.
    Control(NodeId),
    /// A chevron: the row leads somewhere; it is a button.
    Chevron,
    /// The arrow that leaves its box, as Windows' Settings has it: the row
    /// opens a page in the browser; it is a button.
    Link,
}

/// A row of a settings page (see the module). Cloning gives another
/// handle to the same one.
#[derive(Clone)]
pub struct SettingRow(Rc<RowInner>);

struct RowInner {
    base: Base,
    icon: Cell<Option<Icon>>,
    icon_node: Option<NodeId>,
    title: RefCell<String>,
    caption: RefCell<Option<String>>,
    texts: NodeId,
    trailing: Trailing,
    chevron: Option<NodeId>,
    /// It leads somewhere now ([`SettingRow::set_leads`]).
    leads: Cell<bool>,
    corners: Cell<[f32; 4]>,
    shown: RefCell<Option<RowShown>>,
    on_invoke: Handler<()>,
    /// Its foot, when it was given room for a note ([`SettingRow::noted`]).
    foot: RefCell<Option<Foot>>,
    on_fix: Handler<()>,
    /// A picture at its start ([`SettingRow::lead`]).
    lead: RefCell<Option<Picture>>,
    /// Its caption wraps ([`SettingRow::wrap`]).
    wraps: Cell<bool>,
    /// The value it states, read with it ([`SettingRow::fact`]).
    fact: RefCell<Option<String>>,
    /// Its words are read before its control ([`SettingRow::told`]).
    told: Cell<bool>,
}

/// A row's note under its line, with the button that leads to what the
/// note is about: out of the tree while no note shows.
struct Foot {
    /// The row's line, a grid: its parts in the first row, the note and
    /// its button in the second.
    grid: NodeId,
    /// The note, under the title's column.
    holder: NodeId,
    line: NoteLine,
    /// The button, in the trailing column, and what holds it there.
    fix: Option<(Button, NodeId)>,
}

struct RowShown {
    plate: Plate,
    icon: Option<SpriteVisual>,
    chevron: Option<SpriteVisual>,
    texts: Drawing,
}

impl SettingRow {
    /// A row with `icon`, `title`, `caption` (two lines, 56 DIP; none: one
    /// line, 44) and `trailing`. A switch at its end takes the row's title
    /// as its name and its caption as its description.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        icon: Option<Icon>,
        title: &str,
        caption: Option<&str>,
        trailing: Trailing,
    ) -> Result<Self> {
        let height = if caption.is_some() {
            ROW_TWO_LINES
        } else {
            ROW_ONE_LINE
        };
        let node = tree.add(
            Kind::Padding(Insets {
                start: ROW_PAD,
                top: 0.0,
                end: ROW_PAD,
                bottom: 0.0,
            }),
            Props::default(),
        );
        let row = tree.add(
            Kind::Stack(Stack::row().gap(space::SCALE[4]).align(Align::Center)),
            Props {
                min: Size::new(0.0, height),
                flex: 1.0,
                ..Props::default()
            },
        );
        tree.append(node, row);
        let icon_node = icon.map(|_| {
            let n = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(BOX, BOX))),
                Props::default(),
            );
            tree.append(row, n);
            n
        });
        let lines =
            line_height(cx, Style::BODY) + caption.map_or(0.0, |_| line_height(cx, Style::CAPTION));
        let texts = tree.add(
            Kind::Leaf(Leaf::Measured(Rc::new(move |room: Size| {
                Size::new(room.w.min(10_000.0), lines.ceil())
            }))),
            Props::flex(1.0),
        );
        tree.append(row, texts);
        let chevron = match &trailing {
            Trailing::Toggle(t) => {
                t.set_name(title);
                t.set_description(caption.unwrap_or_default());
                tree.append(row, t.node());
                None
            }
            Trailing::Control(n) => {
                tree.append(row, *n);
                None
            }
            Trailing::Chevron | Trailing::Link => {
                let n = tree.add(
                    Kind::Leaf(Leaf::Fixed(Size::new(BOX, BOX))),
                    Props::default(),
                );
                tree.append(row, n);
                Some(n)
            }
            Trailing::Nothing => None,
        };
        Ok(Self(Rc::new(RowInner {
            base: Base::new(cx, node, radius::MD)?,
            icon: Cell::new(icon),
            icon_node,
            title: RefCell::new(title.to_owned()),
            caption: RefCell::new(caption.map(str::to_owned)),
            texts,
            trailing,
            chevron,
            leads: Cell::new(true),
            corners: Cell::new([radius::MD; 4]),
            shown: RefCell::default(),
            on_invoke: Handler::default(),
            foot: RefCell::default(),
            on_fix: Handler::default(),
            lead: RefCell::default(),
            wraps: Cell::new(false),
            fact: RefCell::default(),
            told: Cell::new(false),
        })))
    }

    /// A row whose words are news of their own (where an update stands),
    /// not the name of the control at its end: read as the text they are,
    /// before the control.
    #[must_use]
    pub fn told(self) -> Self {
        self.0.told.set(true);
        self
    }

    /// A row that states a fact: `value`, which the text or badge at its
    /// end shows (made unread there). Read as one text: its title, the
    /// value and its caption.
    #[must_use]
    pub fn fact(self, value: &str) -> Self {
        *self.0.fact.borrow_mut() = Some(value.to_owned());
        self
    }

    /// The fact it states from now on (a reading that changes while the
    /// row is shown; its value at the end shows the same).
    pub fn set_fact(&self, value: &str) {
        *self.0.fact.borrow_mut() = Some(value.to_owned());
    }

    /// The fact it states, if it states one.
    pub fn fact_text(&self) -> Option<String> {
        self.0.fact.borrow().clone()
    }

    /// Its caption wraps: as many lines as the room the row gives it
    /// needs, the row as tall as they make it, with as much room above
    /// its title and under its caption as a row of two lines has (a
    /// tweak's sentence, `07` P2). Before it is shown; a row made with a
    /// caption.
    #[must_use]
    pub fn wrap(self, tree: &mut Tree) -> Self {
        let me = &self.0;
        if me.caption.borrow().is_none() {
            return self;
        }
        me.wraps.set(true);
        let cx = Rc::clone(&me.base.cx);
        let body = line_height(&cx, Style::BODY);
        let small = line_height(&cx, Style::CAPTION);
        let slack = ((ROW_TWO_LINES - body - small) / 2.0).max(0.0);
        let weak = Rc::downgrade(&self.0);
        tree.set_kind(
            me.texts,
            Kind::Leaf(Leaf::Measured(Rc::new(move |room: Size| {
                let w = room.w.min(10_000.0);
                let caption = weak.upgrade().map_or(small, |me| me.caption_height(w));
                Size::new(w, (body + caption).ceil())
            }))),
        );
        tree.set_kind(
            me.base.node,
            Kind::Padding(Insets {
                start: ROW_PAD,
                top: slack,
                end: ROW_PAD,
                bottom: slack,
            }),
        );
        if let Some(&line) = tree.children(me.base.node).first() {
            let props = tree.props(line);
            tree.set_props(
                line,
                Props {
                    min: Size::new(0.0, (body + small).ceil()),
                    ..props
                },
            );
        }
        self
    }

    /// Puts `node` before what it has at its end: words that say more
    /// about what it shows (a tweak's badges, `07` P2). Before it is
    /// shown; the node's widgets are the app's.
    #[must_use]
    pub fn beside(self, tree: &mut Tree, node: NodeId) -> Self {
        let me = &self.0;
        if let Some(&line) = tree.children(me.base.node).first() {
            let parts = tree.children(line).to_vec();
            let at = parts
                .iter()
                .position(|&p| p == me.texts)
                .map_or(parts.len(), |i| i + 1);
            tree.insert(line, at, node);
        }
        self
    }

    /// Puts `node` first in its line (an [`super::order::OrderGroup`]'s
    /// grip). Before it is shown; the node's widget is the group's.
    pub(super) fn start(&self, tree: &mut Tree, node: NodeId) {
        if let Some(&line) = tree.children(self.0.base.node).first() {
            tree.insert(line, 0, node);
        }
    }

    /// Its title and caption's column (where a divider over it starts).
    pub(super) fn words(&self) -> NodeId {
        self.0.texts
    }

    /// Puts `picture` at its start, before its title: an app's own icon
    /// beside its name (`07` P1.1). Before it is shown. Its group's
    /// divider above it starts where its title does.
    #[must_use]
    pub fn lead(self, tree: &mut Tree, picture: &Picture) -> Self {
        if let Some(&line) = tree.children(self.0.base.node).first() {
            tree.insert(line, 0, picture.node());
        }
        *self.0.lead.borrow_mut() = Some(picture.clone());
        self
    }

    /// Gives it room for a note under its line (`07` P0: a conflict's
    /// `warn` caption, `02` §8): under the title, ending where the caption
    /// ends, and, when `fix` names one, a ghost button in the trailing
    /// column that leads to what it is about ([`SettingRow::on_fix`]): its
    /// label, and its name for assistive technology, which says whose it is
    /// (two rows may both show one). Before it is shown.
    pub fn noted(self, tree: &mut Tree, fix: Option<(&str, &str)>) -> Result<Self> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        let Some(&grid) = tree.children(me.base.node).first() else {
            return Ok(self);
        };
        // The line becomes a grid's first row, each part in its column;
        // the note and its button make the second.
        let parts = tree.children(grid).to_vec();
        let texts = parts.iter().position(|&p| p == me.texts).unwrap_or(0);
        let mut columns: Vec<Track> = parts
            .iter()
            .map(|&p| {
                if p == me.texts {
                    Track::Flex(1.0)
                } else {
                    Track::Auto
                }
            })
            .collect();
        if fix.is_some() && texts + 1 == columns.len() {
            columns.push(Track::Auto);
        }
        let last = columns.len() - 1;
        // The room above and under its texts becomes the row's own, so a
        // note follows the caption as the caption follows the title, and
        // the row keeps as much under the note as above the title. Without
        // a note it is as high as before.
        let wraps = me.wraps.get();
        let height = if wraps {
            ROW_TWO_LINES
        } else {
            tree.props(grid).min.h
        };
        let caption = me.caption.borrow().is_some();
        let lines = (line_height(&cx, Style::BODY)
            + if caption {
                line_height(&cx, Style::CAPTION)
            } else {
                0.0
            })
        .ceil();
        let slack = ((height - lines) / 2.0).max(0.0);
        tree.set_kind(
            me.base.node,
            Kind::Padding(Insets {
                start: ROW_PAD,
                top: slack,
                end: ROW_PAD,
                bottom: slack,
            }),
        );
        let props = tree.props(grid);
        tree.set_props(
            grid,
            Props {
                min: Size::new(0.0, lines),
                ..props
            },
        );
        tree.set_kind(
            grid,
            Kind::Grid(
                Grid::new(columns)
                    .rows(vec![
                        if wraps {
                            Track::Auto
                        } else {
                            Track::Fixed(lines)
                        },
                        Track::Auto,
                    ])
                    .gaps(space::SCALE[4], 0.0),
            ),
        );
        for (i, &p) in parts.iter().enumerate() {
            let across = if i == texts {
                Align::Stretch
            } else if i == last {
                Align::End
            } else {
                Align::Start
            };
            let props = tree.props(p);
            tree.set_props(
                p,
                Props {
                    cell: GridCell::at(0, i),
                    align: Some((across, Align::Center)),
                    ..props
                },
            );
        }
        // A little from the caption; under it, with the row's own room,
        // as much as above the title.
        let under = Insets {
            start: 0.0,
            top: space::SCALE[1],
            end: 0.0,
            bottom: space::SCALE[2],
        };
        let holder = tree.add(
            Kind::Padding(under),
            Props {
                cell: GridCell::at(1, texts),
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        let line = NoteLine::new(&cx, tree);
        tree.append(holder, line.node);
        let fix = match fix {
            Some((label, name)) => {
                let b = Button::new(&cx, tree, label, Variant::Ghost)?.named(name);
                let weak = Rc::downgrade(&self.0);
                b.on_invoke(move || {
                    if let Some(me) = weak.upgrade() {
                        me.on_fix.call(());
                    }
                });
                // As far from the note's foot as the note: their middles
                // meet.
                let at = tree.add(
                    Kind::Padding(under),
                    Props {
                        cell: GridCell::at(1, last),
                        align: Some((Align::End, Align::Center)),
                        ..Props::default()
                    },
                );
                tree.append(at, b.node());
                Some((b, at))
            }
            None => None,
        };
        *me.foot.borrow_mut() = Some(Foot {
            grid,
            holder,
            line,
            fix,
        });
        Ok(self)
    }

    /// Puts `node` under its control, in a line of its own between its
    /// first line and its note (a hotkey field's note and the buttons that
    /// answer it, `07` P5), at the control's end edge: the row grows to
    /// hold it, its icon and texts staying where they are. Before it is
    /// shown; a row given room for a note ([`SettingRow::noted`]) with a
    /// control at its end. `node` is as wide as the app makes it.
    #[must_use]
    pub fn under_control(self, tree: &mut Tree, node: NodeId) -> Self {
        self.put_under(tree, node);
        self
    }

    fn put_under(&self, tree: &mut Tree, node: NodeId) {
        let me = &self.0;
        let Trailing::Control(control) = me.trailing else {
            return;
        };
        {
            let foot = me.foot.borrow();
            let Some(f) = foot.as_ref() else {
                return;
            };
            let Kind::Grid(g) = tree.kind(f.grid).clone() else {
                return;
            };
            let first = g.rows.first().copied().unwrap_or(Track::Auto);
            tree.set_kind(
                f.grid,
                Kind::Grid(Grid {
                    rows: vec![first, Track::Auto, Track::Auto],
                    ..g
                }),
            );
            // The note goes under the line added, shown or not.
            let moved = [Some(f.holder), f.fix.as_ref().map(|(_, at)| *at)];
            for n in moved.into_iter().flatten() {
                let props = tree.props(n);
                tree.set_props(
                    n,
                    Props {
                        cell: GridCell {
                            row: 2,
                            ..props.cell
                        },
                        ..props
                    },
                );
            }
            let column = tree.props(control).cell.column;
            let props = tree.props(node);
            tree.set_props(
                node,
                Props {
                    cell: GridCell::at(1, column),
                    align: Some((Align::End, Align::Start)),
                    ..props
                },
            );
            tree.append(f.grid, node);
        }
    }

    /// The note under its line (a row given room for one), and whether
    /// its button shows; the app lays the tree out after. A switch at its
    /// end is described by its caption and the note.
    pub fn set_note(&self, tree: &mut Tree, note: Option<Note>, fix: bool) -> Result<()> {
        let me = &self.0;
        let shown = me.foot.borrow();
        let Some(f) = shown.as_ref() else {
            return Ok(());
        };
        let show = |tree: &mut Tree, node: NodeId, on: bool| {
            let there = tree.parent(node).is_some();
            if on && !there {
                tree.append(f.grid, node);
            } else if !on && there {
                tree.detach(node);
            }
        };
        show(tree, f.holder, note.is_some());
        if let Some((_, at)) = &f.fix {
            show(tree, *at, fix && note.is_some());
        }
        if let Trailing::Toggle(t) = &me.trailing {
            let caption = me.caption.borrow().clone().unwrap_or_default();
            let described = match &note {
                Some(n) if caption.is_empty() => n.text.clone(),
                Some(n) => format!("{caption} {}", n.text),
                None => caption,
            };
            t.set_description(&described);
        }
        f.line.set(tree, note)?;
        Ok(())
    }

    /// The note it shows, if any.
    pub fn note(&self) -> Option<Note> {
        self.0.foot.borrow().as_ref().and_then(|f| f.line.get())
    }

    /// Runs `f` when its note's button is invoked.
    pub fn on_fix(&self, f: impl Fn() + 'static) {
        self.0.on_fix.set(move |()| f());
    }

    /// Runs `f` when a row that leads somewhere is invoked, or a row with
    /// a control at its end is clicked away from it (the whole row is the
    /// pointer's target, `02` §7): what the control does, as the app
    /// gives it.
    pub fn on_invoke(&self, f: impl Fn() + 'static) {
        self.0.on_invoke.set(move |()| f());
    }

    /// Its title and caption from now on (a virtual list's row filled
    /// again). It keeps its height: a row made without a caption shows
    /// none.
    pub fn set_text(&self, title: &str, caption: Option<&str>) -> Result<()> {
        let me = &self.0;
        let caption = caption.filter(|_| me.caption.borrow().is_some());
        if *me.title.borrow() == title && me.caption.borrow().as_deref() == caption {
            return Ok(());
        }
        *me.title.borrow_mut() = title.to_owned();
        if let Some(c) = caption {
            *me.caption.borrow_mut() = Some(c.to_owned());
        }
        if let Trailing::Toggle(t) = &me.trailing {
            t.set_name(title);
            t.set_description(caption.unwrap_or_default());
        }
        if let Some(s) = me.shown.borrow().as_ref() {
            s.texts.repaint()?;
        }
        if me.wraps.get() {
            // The caption may need another line.
            let texts = me.texts;
            me.base.cx.change_tree(move |tree| {
                if tree.contains(texts) {
                    tree.set_props(texts, tree.props(texts));
                }
            });
        }
        Ok(())
    }

    /// Whether a row with a chevron leads somewhere now (a list's row
    /// filled again): if not, the chevron is hidden and the row is read as
    /// the text it is.
    pub fn set_leads(&self, on: bool) -> Result<()> {
        let me = &self.0;
        if me.leads.replace(on) == on {
            return Ok(());
        }
        if let Some(sprite) = me.shown.borrow().as_ref().and_then(|s| s.chevron.as_ref()) {
            sprite.SetIsVisible(on)?;
        }
        me.base.cx.remap();
        Ok(())
    }

    /// Its icon from now on; a row made without one shows none.
    pub fn set_icon(&self, icon: Icon) -> Result<()> {
        let me = &self.0;
        if me.icon_node.is_none() || me.icon.get() == Some(icon) {
            return Ok(());
        }
        me.icon.set(Some(icon));
        if let Some(sprite) = me.shown.borrow().as_ref().and_then(|s| s.icon.as_ref()) {
            sprite.SetBrush(&me.base.cx.icon(icon, me.icon_colour(), BOX)?)?;
        }
        Ok(())
    }

    /// Its corners (a group's first and last rows follow the group's).
    pub fn set_corners(&self, corners: [f32; 4]) -> Result<()> {
        self.0.corners.set(corners);
        let r = corners.iter().copied().fold(0.0, f32::max);
        self.0.base.set_radius(r)?;
        if let Some(s) = self.0.shown.borrow().as_ref() {
            s.plate.set_look(&self.0.base.cx, self.0.look())?;
        }
        Ok(())
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        let me = &self.0;
        if me.base.set_enabled(on)? {
            if let Trailing::Toggle(t) = &me.trailing {
                t.set_enabled(on)?;
            }
            if let Some(s) = me.shown.borrow().as_ref() {
                let cx = &me.base.cx;
                if let (Some(sprite), Some(icon)) = (&s.icon, me.icon.get()) {
                    sprite.SetBrush(&cx.icon(icon, me.icon_colour(), BOX)?)?;
                }
                if let Some(sprite) = &s.chevron {
                    sprite.SetBrush(&cx.icon(me.glyph(), me.glyph_colour(), BOX)?)?;
                }
                s.texts.repaint()?;
            }
        }
        Ok(())
    }
}

impl RowInner {
    fn look(&self) -> Look {
        Look::new(radius::MD, CLEAR, None)
            .corners(self.corners.get())
            .flat()
    }

    /// Its chevron's colour: `text.secondary`, muted when disabled.
    fn glyph_colour(&self) -> Color {
        let cx = &self.base.cx;
        if self.base.enabled() {
            cx.colour(TEXT_SECONDARY)
        } else {
            muted(cx)
        }
    }

    /// Its icon's colour: its title's, as Windows' Settings draws a row's
    /// icon; muted when disabled.
    fn icon_colour(&self) -> Color {
        let cx = &self.base.cx;
        if self.base.enabled() {
            cx.colour(TEXT_PRIMARY)
        } else {
            muted(cx)
        }
    }

    fn leads(&self) -> bool {
        self.leads.get() && matches!(self.trailing, Trailing::Chevron | Trailing::Link)
    }

    /// What its end shows when it leads somewhere.
    fn glyph(&self) -> Icon {
        match self.trailing {
            Trailing::Link => Icon::ExternalLink,
            _ => Icon::ChevronRight,
        }
    }

    /// Its caption's height wrapped in `w` (one line's when it cannot be
    /// measured).
    fn caption_height(&self, w: f32) -> f32 {
        let cx = &self.base.cx;
        let small = line_height(cx, Style::CAPTION);
        match self.caption.borrow().as_deref() {
            Some(c) => cx
                .text
                .measure(c, Style::CAPTION, cx.para(), w.max(1.0))
                .map_or(small, |s| s.h.max(small)),
            None => 0.0,
        }
    }
}

impl Widget for SettingRow {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        let at = me.base.show(tree, scene)?;
        let plate = Plate::new(&cx, &me.base.root, me.look())?;
        // Pressed, its content shrinks (`02` §5) and its plate stays flush
        // with the group's edges.
        me.base.keep_whole(&plate.visual().cast()?)?;
        let place = |n: NodeId, icon: Icon, colour: Color| -> Result<SpriteVisual> {
            let r = tree.absolute(n);
            let s = cx.sprite(&me.base.root, &cx.icon(icon, colour, BOX)?, (BOX, BOX))?;
            s.SetOffset(v3(r.x - at.x, r.y - at.y))?;
            Ok(s)
        };
        let icon = match (me.icon_node, me.icon.get()) {
            (Some(n), Some(i)) => Some(place(n, i, me.icon_colour())?),
            _ => None,
        };
        let chevron = match me.chevron {
            Some(n) => {
                let sprite = place(n, me.glyph(), me.glyph_colour())?;
                sprite.SetIsVisible(me.leads())?;
                Some(sprite)
            }
            None => None,
        };
        let t = tree.absolute(me.texts);
        let weak = Rc::downgrade(&self.0);
        let texts = Drawing::new(
            &cx,
            &me.base.root,
            (t.w, t.h),
            Box::new(move |dc, s| {
                let Some(me) = weak.upgrade() else {
                    return Ok(());
                };
                let cx = &me.base.cx;
                let (title, caption) = if me.base.enabled() {
                    (cx.colour(TEXT_PRIMARY), cx.colour(TEXT_SECONDARY))
                } else {
                    (muted(cx), muted(cx))
                };
                let body = line_height(cx, Style::BODY);
                line(
                    cx,
                    dc,
                    &me.title.borrow(),
                    Style::BODY,
                    title,
                    0.0,
                    body / 2.0,
                    s.Width,
                    s.Width,
                )?;
                if let (Some(c), true) = (me.caption.borrow().as_ref(), me.wraps.get()) {
                    let layout = cx.text.layout(c, Style::CAPTION, cx.para(), s.Width)?;
                    layout.draw(dc, 0.0, cx.snap(body), caption)?;
                } else if let Some(c) = me.caption.borrow().as_ref() {
                    let small = line_height(cx, Style::CAPTION);
                    line(
                        cx,
                        dc,
                        c,
                        Style::CAPTION,
                        caption,
                        0.0,
                        body + small / 2.0,
                        s.Width,
                        s.Width,
                    )?;
                }
                Ok(())
            }),
        )?;
        texts.visual().SetOffset(v3(t.x - at.x, t.y - at.y))?;
        *me.shown.borrow_mut() = Some(RowShown {
            plate,
            icon,
            chevron,
            texts,
        });
        if let Trailing::Toggle(t) = &me.trailing {
            t.show(tree, scene)?;
        }
        if let Some(p) = me.lead.borrow().as_ref() {
            p.show(tree, scene)?;
        }
        if let Some(f) = me.foot.borrow().as_ref() {
            f.line.show(&cx, tree, scene)?;
            if let Some((b, _)) = &f.fix {
                b.show(tree, scene)?;
            }
        }
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        let at = me.base.place(tree)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            let cx = &me.base.cx;
            let put = |sprite: &SpriteVisual, n: NodeId| -> Result<()> {
                let r = tree.absolute(n);
                sprite.SetOffset(v3(r.x - at.x, r.y - at.y))
            };
            if let (Some(sprite), Some(n)) = (&s.icon, me.icon_node) {
                put(sprite, n)?;
            }
            if let (Some(sprite), Some(n)) = (&s.chevron, me.chevron) {
                put(sprite, n)?;
            }
            let t = tree.absolute(me.texts);
            s.texts.visual().SetOffset(v3(t.x - at.x, t.y - at.y))?;
            s.texts.resize(cx, (t.w, t.h))?;
        }
        if let Trailing::Toggle(t) = &me.trailing {
            t.place(tree)?;
        }
        if let Some(p) = me.lead.borrow().as_ref() {
            p.place(tree)?;
        }
        if let Some(f) = me.foot.borrow().as_ref() {
            f.line.place(&me.base.cx, tree)?;
            if let Some((b, _)) = &f.fix {
                b.place(tree)?;
            }
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        map.insert(
            me.base.node,
            Interactive {
                focusable: me.leads(),
                ..me.base.interactive()
            },
        );
        if let Trailing::Toggle(t) = &me.trailing {
            t.interactive(map);
        }
        if let Some((b, _)) = me.foot.borrow().as_ref().and_then(|f| f.fix.as_ref()) {
            b.interactive(map);
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if let Trailing::Toggle(t) = &me.trailing {
            if t.input(window, event)? {
                return Ok(true);
            }
        }
        // Its note's button, which a greyed row keeps: it leads to why.
        let fix = me
            .foot
            .borrow()
            .as_ref()
            .and_then(|f| f.fix.as_ref().map(|(b, _)| b.clone()));
        if let Some(b) = fix {
            if b.input(window, event)? {
                return Ok(true);
            }
        }
        if !me.base.enabled() {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(s) = me.shown.borrow().as_ref() {
                s.plate.hover(on, true)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(n, by) if n == me.base.node => {
                match &me.trailing {
                    Trailing::Toggle(t) if by == By::Pointer => t.toggle()?,
                    Trailing::Chevron | Trailing::Link if me.leads() => me.on_invoke.call(()),
                    Trailing::Control(_) if by == By::Pointer => me.on_invoke.call(()),
                    _ => {}
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        if me.leads() {
            let mut a = Access::new(me.base.node, Role::Button, me.title.borrow().clone());
            a.description = me.caption.borrow().clone().unwrap_or_default();
            a.enabled = me.base.enabled();
            out.push(a);
        }
        if me.told.get() {
            let mut a = Access::new(me.texts, Role::Text, me.title.borrow().clone());
            a.description = me.caption.borrow().clone().unwrap_or_default();
            out.push(a);
        }
        if let Trailing::Toggle(t) = &me.trailing {
            t.access(out);
        }
        if let Some(f) = me.foot.borrow().as_ref() {
            // A switch is described by its note; any other control's note
            // is read as the text it is.
            if let (Some(n), false) = (f.line.get(), matches!(me.trailing, Trailing::Toggle(_))) {
                out.push(Access::new(f.line.node, Role::Text, n.text));
            }
            if let Some((b, _)) = &f.fix {
                b.access(out);
            }
        }
        if let Some(value) = me.fact.borrow().as_ref() {
            let mut a = Access::new(me.base.node, Role::Text, me.title.borrow().clone());
            a.description = me.caption.borrow().clone().unwrap_or_default();
            a.value = Some(value.clone());
            a.enabled = me.base.enabled();
            out.push(a);
        }
        // A row that only says something ("Nothing: Windows is as VANTA
        // found it") is read as the text it is.
        let says = match &me.trailing {
            Trailing::Nothing => true,
            Trailing::Chevron | Trailing::Link => !me.leads(),
            _ => false,
        };
        if says {
            let mut a = Access::new(me.base.node, Role::Text, me.title.borrow().clone());
            a.description = me.caption.borrow().clone().unwrap_or_default();
            // A greyed one is read as unavailable (an app whose icon
            // cannot change, `07` P1.1).
            a.enabled = me.base.enabled();
            out.push(a);
        }
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.plate.hover(me.base.hovered(), false)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------- SettingGroup

/// A card of rows (see the module).
#[derive(Clone)]
pub struct SettingGroup(Rc<GroupInner>);

struct GroupInner {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    name: String,
    rows: Vec<SettingRow>,
    dividers: RefCell<Vec<SpriteVisual>>,
}

impl SettingGroup {
    /// A group named `name` of `rows`, in order.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        rows: Vec<SettingRow>,
    ) -> Result<Self> {
        let node = tree.add(Kind::Stack(Stack::column()), Props::default());
        let n = rows.len();
        let r = radius::LG;
        for (i, row) in rows.iter().enumerate() {
            tree.append(node, row.node());
            let top = if i == 0 { r } else { 0.0 };
            let bottom = if i + 1 == n { r } else { 0.0 };
            row.set_corners([top, top, bottom, bottom])?;
        }
        Ok(Self(Rc::new(GroupInner {
            cx: Rc::clone(cx),
            node,
            root: cx.ui.compositor().CreateContainerVisual()?,
            name: name.to_owned(),
            rows,
            dividers: RefCell::default(),
        })))
    }

    pub fn rows(&self) -> &[SettingRow] {
        &self.0.rows
    }

    /// Shows its first `n` rows and leaves the others out of the tree: a
    /// list whose length changes, its rows made once and filled again
    /// ([`SettingRow::set_text`]). The last shown takes the card's bottom
    /// corners.
    pub fn show_first(&self, tree: &mut Tree, n: usize) -> Result<()> {
        let keep: Vec<bool> = (0..self.0.rows.len()).map(|i| i < n).collect();
        self.show_only(tree, &keep)
    }

    /// Shows the rows `keep` says, in their order, and leaves the others
    /// out of the tree: a list narrowed by a search (`07` P2). The first
    /// shown takes the card's top corners, the last its bottom ones.
    pub fn show_only(&self, tree: &mut Tree, keep: &[bool]) -> Result<()> {
        let me = &self.0;
        let r = radius::LG;
        let wanted = |i: usize| keep.get(i).copied().unwrap_or(false);
        let first = (0..me.rows.len()).find(|&i| wanted(i));
        let last = (0..me.rows.len()).rev().find(|&i| wanted(i));
        let mut at = 0;
        for (i, row) in me.rows.iter().enumerate() {
            let node = row.node();
            let shown = tree.parent(node) == Some(me.node);
            if wanted(i) && !shown {
                tree.insert(me.node, at, node);
            } else if !wanted(i) && shown {
                tree.detach(node);
            }
            if wanted(i) {
                at += 1;
            }
            let top = if Some(i) == first { r } else { 0.0 };
            let bottom = if Some(i) == last { r } else { 0.0 };
            row.set_corners([top, top, bottom, bottom])?;
        }
        Ok(())
    }
}

impl GroupInner {
    /// Each divider starts where the title of the row under it does: 56
    /// DIP after an icon (`02` §7), the row's padding without one.
    fn place_dividers(&self, tree: &Tree) -> Result<()> {
        let at = tree.absolute(self.node);
        let px = 1.0 / self.cx.scale;
        let shown = |row: &SettingRow| tree.parent(row.node()) == Some(self.node);
        // Whether a row above is shown: the first shown has no divider.
        let mut above = self.rows.first().is_some_and(shown);
        for (i, d) in self.dividers.borrow().iter().enumerate() {
            let row = &self.rows[i + 1];
            // A row left out has no divider.
            if !shown(row) || !above {
                above |= shown(row);
                d.SetSize(v2(0.0, 0.0))?;
                continue;
            }
            let r = tree.absolute(row.node());
            let inset = if row.0.lead.borrow().is_some() {
                // Where its title starts, from the row's start edge.
                let t = tree.absolute(row.0.texts);
                if self.cx.rtl() {
                    (r.x + r.w) - (t.x + t.w)
                } else {
                    t.x - r.x
                }
            } else if row.0.icon_node.is_some() {
                DIVIDER_INSET
            } else {
                ROW_PAD
            };
            let length = (at.w - inset).max(0.0);
            d.SetSize(v2(length, px))?;
            d.SetOffset(v3(self.cx.x(inset, length, at.w), r.y - at.y))?;
        }
        Ok(())
    }
}

impl Widget for SettingGroup {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        scene.show(tree, me.node, &me.root)?;
        cx.layer(&me.root, &cx.plate(card(cx), false)?)?;
        for row in &me.rows {
            row.show(tree, scene)?;
        }
        let hair = cx.plate(Look::new(0.0, cx.colour(LINE_SUBTLE), None), false)?;
        let mut dividers = Vec::new();
        for _ in 1..me.rows.len() {
            dividers.push(cx.sprite(&me.root, &hair, (0.0, 0.0))?);
        }
        *me.dividers.borrow_mut() = dividers;
        me.place_dividers(tree)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        for row in &self.0.rows {
            row.place(tree)?;
        }
        self.0.place_dividers(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        for row in &self.0.rows {
            row.interactive(map);
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        for row in &self.0.rows {
            if row.input(window, event)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        out.push(Access::new(self.0.node, Role::Group, self.0.name.clone()));
        for row in &self.0.rows {
            row.access(out);
        }
    }
}

// ------------------------------------------------------------ Disclosure

/// A title that shows or hides what it holds (see the module). The app
/// puts the content in [`Disclosure::content`]; when the user invokes the
/// title, [`Disclosure::on_toggle`] tells the app, which calls
/// [`Disclosure::set_expanded`] and lays the tree out again.
#[derive(Clone)]
pub struct Disclosure(Rc<DiscInner>);

struct DiscInner {
    base: Base,
    node: NodeId,
    /// What it holds, padded: a panel joined to the title's bottom edge,
    /// as Windows' expanding settings cards.
    panel: NodeId,
    content: NodeId,
    title: String,
    expanded: Cell<bool>,
    shown: RefCell<Option<DiscShown>>,
    on_toggle: Handler<bool>,
}

struct DiscShown {
    plate: Plate,
    chevron: SpriteVisual,
    title: Drawing,
    panel: ContainerVisual,
    panel_plate: SpriteVisual,
    /// The scene's visual for what it holds (shown in the panel).
    _content: ContainerVisual,
}

impl Disclosure {
    /// A disclosure reading `title`, showing what it holds when
    /// `expanded`.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, title: &str, expanded: bool) -> Result<Self> {
        let node = tree.add(Kind::Stack(Stack::column()), Props::default());
        let header = tree.add(
            Kind::Leaf(Leaf::Measured(Rc::new(|room: Size| {
                Size::new(room.w.min(10_000.0), ROW_ONE_LINE)
            }))),
            Props::default(),
        );
        tree.append(node, header);
        // Its content starts where the title does.
        let panel = tree.add(
            Kind::Padding(Insets {
                start: ROW_PAD,
                top: space::SCALE[3],
                end: ROW_PAD,
                bottom: space::SCALE[4],
            }),
            Props::default(),
        );
        let content = tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[2])),
            Props::default(),
        );
        tree.append(panel, content);
        if expanded {
            tree.append(node, panel);
        }
        Ok(Self(Rc::new(DiscInner {
            base: Base::new(cx, header, radius::MD)?,
            node,
            panel,
            content,
            title: title.to_owned(),
            expanded: Cell::new(expanded),
            shown: RefCell::default(),
            on_toggle: Handler::default(),
        })))
    }

    /// Where what it holds goes.
    pub fn content(&self) -> NodeId {
        self.0.content
    }

    /// Its title, which takes input.
    pub fn header(&self) -> NodeId {
        self.0.base.node
    }

    pub fn expanded(&self) -> bool {
        self.0.expanded.get()
    }

    /// Runs `f` with what the user asked for: expanded or not.
    pub fn on_toggle(&self, f: impl Fn(bool) + 'static) {
        self.0.on_toggle.set(f);
    }

    /// Turns it on or off: off, it takes no input, and its title and
    /// chevron are muted.
    pub fn set_enabled(&self, on: bool) -> Result<()> {
        let me = &self.0;
        if me.base.set_enabled(on)? {
            if let Some(s) = me.shown.borrow().as_ref() {
                let cx = &me.base.cx;
                s.chevron
                    .SetBrush(&cx.icon(Icon::ChevronDown, me.glyph_colour(), BOX)?)?;
                s.title.repaint()?;
            }
            me.show_state(false)?;
        }
        Ok(())
    }

    /// Shows or hides what it holds: the app lays the tree out after it.
    /// Shown, it comes in with `m.pop`; the chevron turns with `m.snap`.
    pub fn set_expanded(&self, tree: &mut Tree, on: bool) -> Result<()> {
        let me = &self.0;
        if me.expanded.replace(on) == on {
            return Ok(());
        }
        if on {
            tree.append(me.node, me.panel);
        } else {
            tree.detach(me.panel);
        }
        me.show_state(true)
    }
}

impl DiscInner {
    fn glyph_colour(&self) -> Color {
        let cx = &self.base.cx;
        if self.base.enabled() {
            cx.colour(TEXT_SECONDARY)
        } else {
            muted(cx)
        }
    }

    fn show_state(&self, animate: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let on = self.expanded.get();
        let cx = &self.base.cx;
        let motion = cx.motion();
        // Open, the title's bottom corners meet the panel's top edge.
        let corners = if on {
            [radius::MD, radius::MD, 0.0, 0.0]
        } else {
            [radius::MD; 4]
        };
        s.plate.set_look(
            cx,
            neutral(cx, radius::MD, self.base.enabled()).corners(corners),
        )?;
        // The panel fades in (`m.pop`; a short fade with reduced motion).
        // Its visual is the scene's, which places it: only its opacity
        // moves here.
        let opacity = HSTRING::from("Opacity");
        s.panel.StopAnimation(&opacity)?;
        s.panel.SetIsVisible(on)?;
        s.panel.SetOpacity(1.0)?;
        let angle = if on { 180.0 } else { 0.0 };
        let name = HSTRING::from("RotationAngleInDegrees");
        if !animate {
            s.chevron.StopAnimation(&name)?;
            return s.chevron.SetRotationAngleInDegrees(angle);
        }
        let content = s.panel.clone();
        let chevron = s.chevron.clone();
        let fade: Option<CompositionAnimation> = match (on, motion.reduced()) {
            (false, _) => None,
            (true, false) => Some(motion.spring(POP, Some(0.0), 1.0)?.cast()?),
            (true, true) => Some(
                motion
                    .keyframes(REDUCED_FADE, &[(0.0, 0.0), (1.0, 1.0)])?
                    .cast()?,
            ),
        };
        let turn = if motion.reduced() {
            chevron.StopAnimation(&name)?;
            chevron.SetRotationAngleInDegrees(angle)?;
            None
        } else {
            Some(motion.spring(SNAP, None, angle)?)
        };
        motion.batch(
            move || {
                if let Some(fade) = &fade {
                    content.SetOpacity(0.0)?;
                    content.StartAnimation(&opacity, fade)?;
                }
                if let Some(turn) = &turn {
                    chevron.StartAnimation(&name, turn)?;
                }
                Ok(())
            },
            || {},
        )
    }

    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let (w, h) = self.base.size();
        let x = cx.x(w - ROW_PAD - BOX, BOX, w);
        s.chevron.SetOffset(v3(x, cx.snap((h - BOX) / 2.0)))?;
        s.title.resize(cx, (w, h))
    }

    /// The panel's plate, a pixel taller than the panel: its top edge lies
    /// on the title's bottom edge, one hairline between them.
    fn place_panel(&self, tree: &Tree) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        if !self.expanded.get() {
            return Ok(());
        }
        let r = tree.frame(self.panel);
        let px = 1.0 / self.base.cx.scale;
        s.panel_plate.SetOffset(v3(0.0, -px))?;
        s.panel_plate.SetSize(v2(r.w, r.h + px))
    }
}

impl Widget for Disclosure {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        me.base.show(tree, scene)?;
        let plate = Plate::new(&cx, &me.base.root, neutral(&cx, radius::MD, true))?;
        let chevron = cx.sprite(
            &me.base.root,
            &cx.icon(Icon::ChevronDown, me.glyph_colour(), BOX)?,
            (BOX, BOX),
        )?;
        chevron.SetCenterPoint(Vector3 {
            X: BOX / 2.0,
            Y: BOX / 2.0,
            Z: 0.0,
        })?;
        let weak = Rc::downgrade(&self.0);
        let title = Drawing::new(
            &cx,
            &me.base.root,
            me.base.size(),
            Box::new(move |dc, s| {
                let Some(me) = weak.upgrade() else {
                    return Ok(());
                };
                let cx = &me.base.cx;
                let colour = if me.base.enabled() {
                    cx.colour(TEXT_PRIMARY)
                } else {
                    muted(cx)
                };
                let room = s.Width - 2.0 * ROW_PAD - BOX - space::SCALE[3];
                // Regular, as a row's title is: the header is a row of the
                // list it stands in (Windows 11's expanders).
                line(
                    cx,
                    dc,
                    &me.title,
                    Style::BODY,
                    colour,
                    ROW_PAD,
                    s.Height / 2.0,
                    room,
                    s.Width,
                )
            }),
        )?;
        let panel = cx.ui.compositor().CreateContainerVisual()?;
        scene.show(tree, me.panel, &panel)?;
        let look = Look::new(
            radius::MD,
            cx.colour(BG_RAISED),
            Some(cx.colour(LINE_SUBTLE)),
        )
        .corners([0.0, 0.0, radius::MD, radius::MD]);
        let panel_plate = cx.sprite(&panel, &cx.plate(look, false)?, (1.0, 1.0))?;
        let content = cx.ui.compositor().CreateContainerVisual()?;
        scene.show(tree, me.content, &content)?;
        *me.shown.borrow_mut() = Some(DiscShown {
            plate,
            chevron,
            title,
            panel,
            panel_plate,
            _content: content,
        });
        me.show_state(false)?;
        me.place_panel(tree)?;
        me.arrange()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.base.place(tree)?;
        self.0.place_panel(tree)?;
        self.0.arrange()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        map.insert(self.0.base.node, self.0.base.interactive());
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.base.enabled() {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(s) = me.shown.borrow().as_ref() {
                s.plate.hover(on, true)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(n, _) if n == me.base.node => {
                me.on_toggle.call(!me.expanded.get());
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::Button, me.title.clone());
        a.enabled = me.base.enabled();
        a.expanded = Some(me.expanded.get());
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.plate.hover(me.base.hovered(), false)?;
        }
        Ok(())
    }
}

// ------------------------------------------------------------ EmptyState

/// Nothing here yet (see the module): an icon in a well (what is missing,
/// not the action), one sentence, one action, in the accent: it is what
/// the surface is for.
#[derive(Clone)]
pub struct EmptyState(Rc<EmptyInner>);

struct EmptyInner {
    cx: Rc<Context>,
    node: NodeId,
    well: NodeId,
    text_node: NodeId,
    root: ContainerVisual,
    icon: Icon,
    text: String,
    action: Button,
    shown: RefCell<Option<(SpriteVisual, Drawing)>>,
}

impl EmptyState {
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        icon: Icon,
        text: &str,
        action: &str,
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[4]).align(Align::Center)),
            Props::default(),
        );
        let well = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(EMPTY_WELL, EMPTY_WELL))),
            Props::default(),
        );
        tree.append(node, well);
        let text_node = tree.add(
            Kind::Leaf(cx.text.leaf(
                text,
                Style::BODY,
                cx.para().align(crate::text::TextAlign::Center),
            )),
            Props::default(),
        );
        tree.append(node, text_node);
        let action = Button::new(cx, tree, action, Variant::Primary)?;
        tree.append(node, action.node());
        Ok(Self(Rc::new(EmptyInner {
            cx: Rc::clone(cx),
            node,
            well,
            text_node,
            root: cx.ui.compositor().CreateContainerVisual()?,
            icon,
            text: text.to_owned(),
            action,
            shown: RefCell::default(),
        })))
    }

    pub fn action(&self) -> &Button {
        &self.0.action
    }
}

impl Widget for EmptyState {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.cx);
        scene.show(tree, me.node, &me.root)?;
        let at = tree.absolute(me.node);
        let w = tree.absolute(me.well);
        let well = cx.sprite(
            &me.root,
            &cx.plate(
                Look::new(
                    EMPTY_WELL / 2.0,
                    cx.colour(BG_INSET),
                    Some(cx.colour(LINE_SUBTLE)),
                ),
                false,
            )?,
            (EMPTY_WELL, EMPTY_WELL),
        )?;
        well.SetOffset(v3(w.x - at.x, w.y - at.y))?;
        let icon = cx.sprite(
            &well.cast()?,
            &cx.icon(me.icon, cx.colour(TEXT_SECONDARY), BOX)?,
            (BOX, BOX),
        )?;
        let inset = (EMPTY_WELL - BOX) / 2.0;
        icon.SetOffset(v3(inset, inset))?;
        let t = tree.absolute(me.text_node);
        let text = me.text.clone();
        let paint = Rc::clone(&cx);
        let drawing = Drawing::new(
            &cx,
            &me.root,
            (t.w, t.h),
            Box::new(move |dc, s| {
                let para = paint.para().align(crate::text::TextAlign::Center);
                paint.text.layout(&text, Style::BODY, para, s.Width)?.draw(
                    dc,
                    0.0,
                    0.0,
                    paint.colour(TEXT_SECONDARY),
                )
            }),
        )?;
        drawing.visual().SetOffset(v3(t.x - at.x, t.y - at.y))?;
        *me.shown.borrow_mut() = Some((well, drawing));
        me.action.show(tree, scene)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        if let Some((well, d)) = me.shown.borrow().as_ref() {
            // Centred in a column that may have changed its width: the
            // well moves with the sentence and the action.
            let at = tree.absolute(me.node);
            let w = tree.absolute(me.well);
            well.SetOffset(v3(w.x - at.x, w.y - at.y))?;
            let t = tree.absolute(me.text_node);
            d.visual().SetOffset(v3(t.x - at.x, t.y - at.y))?;
            d.resize(&me.cx, (t.w, t.h))?;
        }
        me.action.place(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        self.0.action.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        self.0.action.input(window, event)
    }

    fn access(&self, out: &mut Vec<Access>) {
        out.push(Access::new(
            self.0.text_node,
            Role::Text,
            self.0.text.clone(),
        ));
        self.0.action.access(out);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.0.action.pin(pin)
    }
}
