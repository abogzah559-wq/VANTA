//! The widget pages (F1.8): every widget of `vanta_ui::widgets`. A table
//! on each page shows its widgets in every state (at rest, hovered,
//! pressed, focused, disabled), held there and taking no input; beside it
//! the same widgets are live, to try with the pointer and the keyboard.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::icon::Icon;
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{
    Align, Grid, GridCell, Insets, Kind, NodeId, Props, Size, Stack, Track, Tree,
};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::widget::{LABEL_GAP, MARK, SLIDER as SLIDER_HEIGHT};
use vanta_ui::tokens::{radius, space, Token, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::choice::{Checkbox, RadioGroup, Toggle};
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{Card, Disclosure, EmptyState, SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::layer::Layer;
use vanta_ui::widgets::pick::{SectionRail, Segmented, Tabs};
use vanta_ui::widgets::progress::{ProgressBar, ProgressRing, Skeleton, Spin, Spinner};
use vanta_ui::widgets::range::{RangeSlider, Slider, Stepper};
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::slide::SlideConfirm;
use vanta_ui::widgets::status::{Badge, Banner, Chip, FilterChips, KeyCap, Tone};
use vanta_ui::widgets::tip::Tips;
use vanta_ui::widgets::{Access, Checked, Context, Drawing, Pin, Range, Role, Widget};
use vanta_ui::Window;
use windows::core::Result;
use windows::UI::Composition::ContainerVisual;

use super::{keep_last_words, keep_numbers, Drawn, Kit, Which};
use crate::i18n::{tr, trf};

mod charts;
mod colours;
mod fields;
mod floating;
mod long;
mod preview;
pub(crate) mod shortcuts;
mod sidebar;
mod titlebar;
mod wizard;

/// How long the Progress page's wait lasts.
const WAIT: Duration = Duration::from_secs(3);

/// The Progress page's two sizes of ring and spinner, DIPs.
const SIZES: [f32; 2] = [20.0, 40.0];

/// `rows` of a Progress card are as tall as its larger rings, so the
/// captions of the three cards side by side stand on the same lines.
fn as_tall_as_a_ring(b: &mut Builder, rows: &[NodeId]) {
    for &row in rows {
        let props = b.tree.props(row);
        b.tree.set_props(
            row,
            Props {
                min: Size::new(0.0, SIZES[1]),
                ..props
            },
        );
    }
}
/// A slider's length on these pages.
const SLIDER: f32 = 200.0;
const SLIDER_LIVE: f32 = 280.0;

/// A row of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Rest,
    Hover,
    Press,
    Focus,
    Disabled,
}

impl State {
    const ALL: [State; 5] = [
        State::Rest,
        State::Hover,
        State::Press,
        State::Focus,
        State::Disabled,
    ];

    fn name(self) -> &'static str {
        match self {
            State::Rest => tr("At rest"),
            State::Hover => tr("Hovered"),
            State::Press => tr("Pressed"),
            State::Focus => tr("Focused"),
            State::Disabled => tr("Disabled"),
        }
    }

    fn pin(self) -> Option<Pin> {
        match self {
            State::Hover => Some(Pin::Hover),
            State::Press => Some(Pin::Press),
            State::Focus => Some(Pin::Focus),
            State::Rest | State::Disabled => None,
        }
    }

    fn enabled(self) -> bool {
        self != State::Disabled
    }
}

/// Holds a widget in a state (when the table's default, the widget's own
/// [`Widget::pin`], is not what shows it).
type Pinner = Box<dyn Fn(Pin) -> Result<()>>;
/// Takes a page's tooltips once they are made.
type Tipped = Box<dyn Fn(&Tips) -> Result<()>>;

/// What a page shows, in the order it is shown: a node before what it
/// holds.
enum Item {
    Widget(Rc<dyn Widget>),
    Label {
        node: NodeId,
        text: String,
        style: Style,
        colour: Token,
    },
}

/// A page's nodes and widgets, made before the layout.
pub(crate) struct Nodes {
    items: Vec<Item>,
    live: Vec<Rc<dyn Widget>>,
    pins: Vec<Box<dyn Fn() -> Result<()>>>,
    tips: Vec<(NodeId, String)>,
    /// Names the page gives widgets in place of their own, where two
    /// would be the same to assistive technology.
    named: Vec<(NodeId, String)>,
    /// The state tables' pictures of a disabled widget.
    inactive: Vec<NodeId>,
    /// What takes the page's tooltips once they are made.
    tipped: Vec<Tipped>,
    disclosures: Vec<Disclosure>,
    /// Breaks the links between widgets when the page goes.
    cut: Vec<Box<dyn FnOnce()>>,
}

/// The page on show. Cloning gives another handle to the same one.
#[derive(Clone)]
pub(crate) struct Page(Rc<Inner>);

struct Inner {
    widgets: Vec<Rc<dyn Widget>>,
    live: Vec<Rc<dyn Widget>>,
    /// The page's own texts: captions, column and row names.
    labels: Vec<(NodeId, String)>,
    named: HashMap<NodeId, String>,
    inactive: Vec<NodeId>,
    tips: Option<Tips>,
    disclosures: Vec<Disclosure>,
    cut: RefCell<Vec<Box<dyn FnOnce()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        for cut in self.cut.get_mut().drain(..) {
            cut();
        }
    }
}

impl Page {
    /// Makes the nodes of page `which` in `parent`.
    pub fn nodes(
        kit: &Kit,
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        parent: NodeId,
        top: NodeId,
        which: Which,
    ) -> Result<Nodes> {
        let mut b = Builder::new(kit, cx, layer, tree, top);
        match which {
            Which::Buttons => buttons(&mut b, parent)?,
            Which::Choices => choices(&mut b, parent)?,
            Which::Segments => segments(&mut b, parent)?,
            Which::Values => values(&mut b, parent)?,
            Which::Progress => progress(&mut b, parent)?,
            Which::Labels => labels(&mut b, parent)?,
            Which::Settings => settings(&mut b, parent)?,
            Which::Messages => messages(&mut b, parent)?,
            Which::Fields => fields::fields(&mut b, parent)?,
            Which::Lists => floating::lists(&mut b, parent)?,
            Which::Dialogs => floating::dialogs(&mut b, parent)?,
            Which::Long => long::long(&mut b, parent)?,
            Which::Colours => colours::colours(&mut b, parent)?,
            Which::Shortcuts => shortcuts::shortcuts(&mut b, parent)?,
            Which::Preview => preview::preview(&mut b, parent)?,
            Which::Charts => charts::charts(&mut b, parent)?,
            Which::Sidebar => sidebar::sidebar(&mut b, parent)?,
            Which::TitleBar => titlebar::titlebar(&mut b, parent)?,
            Which::Wizard => wizard::wizard(&mut b, parent)?,
            Which::Motion | Which::Glass | Which::Icons | Which::Micro => {}
        }
        Ok(b.nodes)
    }

    /// The Icons page's view in `parent`: its cards (`content`), which the
    /// Gallery draws, scroll in it down to the window's foot, the gutter
    /// the view's last room.
    pub fn icons_view(
        kit: &Kit,
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        parent: NodeId,
        top: NodeId,
        content: NodeId,
    ) -> Result<Nodes> {
        let mut b = Builder::new(kit, cx, layer, tree, top);
        let room = b.tree.add(
            Kind::Padding(Insets {
                bottom: space::PAGE_GUTTER,
                ..Insets::default()
            }),
            Props::default(),
        );
        b.tree.append(room, content);
        let view = ScrollView::new(b.cx, b.tree, room, Which::Icons.title())?;
        let node = view.node();
        b.live(parent, view);
        let props = b.tree.props(node);
        b.tree.set_props(
            node,
            Props {
                align: Some((Align::Stretch, Align::Stretch)),
                flex: 1.0,
                ..props
            },
        );
        Ok(b.nodes)
    }

    /// Shows `nodes` where the layout put them; tooltips go in `layer`,
    /// above all else.
    pub fn show(
        kit: &Kit,
        cx: &Rc<Context>,
        tree: &Tree,
        scene: &mut Scene,
        drawn: &mut Vec<Drawn>,
        nodes: Nodes,
        layer: &ContainerVisual,
    ) -> Result<Self> {
        let mut widgets = Vec::new();
        let mut labels = Vec::new();
        for item in nodes.items {
            match item {
                Item::Widget(w) => {
                    w.show(tree, scene)?;
                    widgets.push(w);
                }
                Item::Label {
                    node,
                    text,
                    style,
                    colour,
                } => {
                    drawn.push(kit.draw(tree, scene, node, kit.text(&text, style, colour))?);
                    labels.push((node, text));
                }
            }
        }
        for pin in &nodes.pins {
            pin()?;
        }
        // A widget that notes its own tooltips (the title bar) needs them
        // too, whether or not the page has any of its own.
        let tips = if nodes.tips.is_empty() && nodes.tipped.is_empty() {
            None
        } else {
            let tips = Tips::new(cx, layer)?;
            for (node, text) in &nodes.tips {
                tips.add(*node, text);
            }
            for f in &nodes.tipped {
                f(&tips)?;
            }
            tips.place(tree);
            Some(tips)
        };
        Ok(Self(Rc::new(Inner {
            widgets,
            live: nodes.live,
            labels,
            named: nodes.named.into_iter().collect(),
            inactive: nodes.inactive,
            tips,
            disclosures: nodes.disclosures,
            cut: RefCell::new(nodes.cut),
        })))
    }

    /// The layout moved things.
    pub fn place(&self, tree: &Tree) -> Result<()> {
        for w in &self.0.widgets {
            w.place(tree)?;
        }
        if let Some(tips) = &self.0.tips {
            tips.place(tree);
        }
        Ok(())
    }

    /// What of the page takes input, and how.
    pub fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        for w in &self.0.live {
            w.interactive(map);
        }
    }

    /// The window's input; whether a widget took it.
    pub fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        if let Some(tips) = &self.0.tips {
            tips.input(window, event)?;
        }
        for w in &self.0.live {
            if w.input(window, event)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// What its live widgets are to assistive technology.
    pub fn access(&self) -> Vec<Access> {
        let mut out = Vec::new();
        for w in &self.0.live {
            w.access(&mut out);
        }
        for a in &mut out {
            if let Some(name) = self.0.named.get(&a.node) {
                a.name.clone_from(name);
            }
        }
        out
    }

    /// Its own texts, to assistive technology. (The widgets the state
    /// tables show are pictures of a state, not controls: they are not
    /// there.)
    pub fn labels(&self) -> Vec<Access> {
        self.0
            .labels
            .iter()
            .map(|(node, text)| Access::new(*node, Role::Text, text.clone()))
            .collect()
    }

    /// Its pictures of a disabled widget.
    pub fn inactive(&self) -> &[NodeId] {
        &self.0.inactive
    }

    /// Its disclosures, in order: the Gallery shows or hides what they hold.
    pub fn disclosure(&self, i: usize) -> Option<Disclosure> {
        self.0.disclosures.get(i).cloned()
    }

    pub fn disclosures(&self) -> usize {
        self.0.disclosures.len()
    }

    pub fn tips(&self) -> Option<&Tips> {
        self.0.tips.as_ref()
    }
}

/// Makes a page's nodes.
struct Builder<'a> {
    kit: &'a Kit,
    cx: &'a Rc<Context>,
    /// What floats over the page.
    layer: &'a Layer,
    tree: &'a mut Tree,
    /// Over the page, the window's own title bar's place.
    top: NodeId,
    /// Where a table's column names sit over their column: the middle, or
    /// the start where its widgets are as wide as it (fields).
    heads: Align,
    nodes: Nodes,
}

impl<'a> Builder<'a> {
    fn new(
        kit: &'a Kit,
        cx: &'a Rc<Context>,
        layer: &'a Layer,
        tree: &'a mut Tree,
        top: NodeId,
    ) -> Self {
        Self {
            kit,
            cx,
            layer,
            tree,
            top,
            heads: Align::Center,
            nodes: Nodes {
                items: Vec::new(),
                live: Vec::new(),
                pins: Vec::new(),
                tips: Vec::new(),
                named: Vec::new(),
                inactive: Vec::new(),
                tipped: Vec::new(),
                disclosures: Vec::new(),
                cut: Vec::new(),
            },
        }
    }
}

impl Builder<'_> {
    /// Puts `node` in `parent`, aligned `align` there.
    fn put(&mut self, parent: NodeId, node: NodeId, align: (Align, Align)) {
        let props = self.tree.props(node);
        self.tree.set_props(
            node,
            Props {
                align: Some(align),
                ..props
            },
        );
        self.tree.append(parent, node);
    }

    /// Shows `w` in `parent`; it takes no input.
    fn still<W: Widget + 'static>(&mut self, parent: NodeId, w: W) -> Rc<dyn Widget> {
        self.put(parent, w.node(), (Align::Start, Align::Center));
        let w: Rc<dyn Widget> = Rc::new(w);
        self.nodes.items.push(Item::Widget(Rc::clone(&w)));
        w
    }

    /// Shows `w` in `parent`, taking input.
    fn live<W: Widget + 'static>(&mut self, parent: NodeId, w: W) -> Rc<dyn Widget> {
        let w = self.still(parent, w);
        self.nodes.live.push(Rc::clone(&w));
        w
    }

    /// Shows `w`, whose node is in the layer over the page already (a
    /// popup), taking input.
    fn floating<W: Widget + 'static>(&mut self, w: W) -> Rc<dyn Widget> {
        let w: Rc<dyn Widget> = Rc::new(w);
        self.nodes.items.push(Item::Widget(Rc::clone(&w)));
        self.nodes.live.push(Rc::clone(&w));
        w
    }

    fn label(&mut self, parent: NodeId, text: &str, style: Style, colour: Token) -> NodeId {
        let node = self.kit.label(self.tree, text, style);
        self.tree.append(parent, node);
        self.nodes.items.push(Item::Label {
            node,
            text: text.to_owned(),
            style,
            colour,
        });
        node
    }

    /// A caption over what follows.
    fn caption(&mut self, parent: NodeId, text: &str) -> NodeId {
        self.label(parent, text, Style::CAPTION, TEXT_SECONDARY)
    }

    fn stack(&mut self, parent: NodeId, stack: Stack, props: Props) -> NodeId {
        let node = self.tree.add(Kind::Stack(stack), props);
        self.tree.append(parent, node);
        node
    }

    fn column(&mut self, parent: NodeId, gap: f32) -> NodeId {
        self.stack(
            parent,
            Stack::column().gap(gap).align(Align::Start),
            Props::default(),
        )
    }

    fn row(&mut self, parent: NodeId, gap: f32) -> NodeId {
        self.stack(
            parent,
            Stack::row().gap(gap).align(Align::Center),
            Props::default(),
        )
    }

    /// A card in `parent` taking `flex` of a row's room: its title and
    /// what it is about over its content, which it returns.
    fn card(
        &mut self,
        parent: NodeId,
        title: &str,
        about: Option<&str>,
        flex: f32,
    ) -> Result<NodeId> {
        let card = Card::new(self.cx, self.tree, space::SCALE[4])?;
        let props = self.tree.props(card.node());
        self.tree.set_props(card.node(), Props { flex, ..props });
        self.tree.append(parent, card.node());
        let content = card.content();
        self.nodes.items.push(Item::Widget(Rc::new(card)));
        let heading = self.column(content, space::SCALE[1]);
        self.label(heading, title, Style::TITLE, TEXT_PRIMARY);
        if let Some(about) = about {
            self.caption(heading, &keep_numbers(&keep_last_words(about)));
        }
        Ok(content)
    }

    /// A card in `cell` of `grid`: the node its content goes in.
    fn card_at(
        &mut self,
        grid: NodeId,
        cell: GridCell,
        title: &str,
        about: Option<&str>,
    ) -> Result<NodeId> {
        let content = self.card(grid, title, about, 0.0)?;
        // The content's parent is the card's node.
        if let Some(card) = self.tree.parent(content) {
            let props = self.tree.props(card);
            self.tree.set_props(card, Props { cell, ..props });
        }
        Ok(content)
    }

    /// Rows with a caption at their start, the captions in a column of
    /// their own: the nodes the rows' content goes in.
    fn rows(&mut self, parent: NodeId, captions: &[&str]) -> Vec<NodeId> {
        let grid = self.tree.add(
            Kind::Grid(
                Grid::new(vec![Track::Auto, Track::Auto]).gaps(space::SCALE[6], space::SCALE[4]),
            ),
            Props::aligned(Align::Start, Align::Start),
        );
        self.tree.append(parent, grid);
        let mut rows = Vec::new();
        for (r, &caption) in captions.iter().enumerate() {
            let label = self.caption(grid, caption);
            self.tree.set_props(
                label,
                Props {
                    cell: GridCell::at(r, 0),
                    align: Some((Align::Start, Align::Center)),
                    ..Props::default()
                },
            );
            let row = self.tree.add(
                Kind::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
                Props {
                    cell: GridCell::at(r, 1),
                    align: Some((Align::Start, Align::Center)),
                    ..Props::default()
                },
            );
            self.tree.append(grid, row);
            rows.push(row);
        }
        rows
    }

    /// A caption in a cell of `grid`.
    fn cell(&mut self, grid: NodeId, text: &str, cell: GridCell, align: Align) {
        let node = self.caption(grid, text);
        self.tree.set_props(
            node,
            Props {
                cell,
                align: Some((align, Align::Center)),
                ..Props::default()
            },
        );
    }

    /// A table: a column for each of `columns` (under `groups`, each over
    /// as many columns as it says, a wider gap between groups), a row for
    /// each state; no header row when nothing names the columns. `make`
    /// makes the widget of a column in a state, and how to hold it there
    /// when its own [`Widget::pin`] does not. A row `tall` DIP high when
    /// given (room for what shows above a pressed slider) has its widgets
    /// at its bottom, its caption level with them.
    fn table(
        &mut self,
        parent: NodeId,
        groups: &[(&str, usize)],
        columns: &[&str],
        tall: Option<(State, f32)>,
        make: impl FnMut(&mut Self, usize, State) -> Result<(Rc<dyn Widget>, Option<Pinner>)>,
    ) -> Result<()> {
        self.table_of(parent, groups, columns, &State::ALL, tall, make)
    }

    /// [`Builder::table`] with a row for each of `states` only (a widget
    /// with no look for some).
    fn table_of(
        &mut self,
        parent: NodeId,
        groups: &[(&str, usize)],
        columns: &[&str],
        states: &[State],
        tall: Option<(State, f32)>,
        mut make: impl FnMut(&mut Self, usize, State) -> Result<(Rc<dyn Widget>, Option<Pinner>)>,
    ) -> Result<()> {
        let n = columns.len();
        let named = columns.iter().any(|c| !c.is_empty());
        let header = match (groups.is_empty(), named) {
            (false, _) => 2,
            (true, true) => 1,
            (true, false) => 0,
        };
        // The captions' column, then each group's columns, an empty one
        // between two groups (one more gap there).
        let spans: Vec<usize> = if groups.is_empty() {
            vec![n]
        } else {
            groups.iter().map(|&(_, span)| span).collect()
        };
        let mut tracks = vec![Track::Auto];
        let mut at = Vec::with_capacity(n);
        for (g, &span) in spans.iter().enumerate() {
            if g > 0 {
                tracks.push(Track::Fixed(0.0));
            }
            for _ in 0..span {
                at.push(tracks.len());
                tracks.push(Track::Auto);
            }
        }
        let mut rows = vec![Track::Auto; header + states.len()];
        if let Some((state, h)) = tall {
            if let Some(i) = states.iter().position(|&s| s == state) {
                rows[header + i] = Track::Fixed(h);
            }
        }
        let grid = self.tree.add(
            Kind::Grid(
                Grid::new(tracks)
                    .rows(rows)
                    .gaps(space::SCALE[6], space::SCALE[3]),
            ),
            Props::aligned(Align::Start, Align::Start),
        );
        self.tree.append(parent, grid);
        let mut first = 0;
        for &(name, span) in groups {
            self.cell(
                grid,
                name,
                GridCell::at(0, at[first]).span(1, span),
                Align::Center,
            );
            first += span;
        }
        if header > 0 {
            for (c, &name) in columns.iter().enumerate() {
                self.cell(grid, name, GridCell::at(header - 1, at[c]), self.heads);
            }
        }
        for (r, &state) in states.iter().enumerate() {
            let row = header + r;
            let low = tall.is_some_and(|(s, _)| s == state);
            if low {
                // Level with the widgets at the row's bottom: in a box as
                // high as they are.
                let line = self.tree.add(
                    Kind::Grid(
                        Grid::new(vec![Track::Auto]).rows(vec![Track::Fixed(SLIDER_HEIGHT)]),
                    ),
                    Props {
                        cell: GridCell::at(row, 0),
                        align: Some((Align::Start, Align::End)),
                        ..Props::default()
                    },
                );
                self.tree.append(grid, line);
                self.cell(line, state.name(), GridCell::at(0, 0), Align::Start);
            } else {
                self.cell(grid, state.name(), GridCell::at(row, 0), Align::Start);
            }
            let vertical = if low { Align::End } else { Align::Center };
            for (c, &column) in at.iter().enumerate() {
                let (w, pinner) = make(self, c, state)?;
                let node = w.node();
                let props = self.tree.props(node);
                self.tree.set_props(
                    node,
                    Props {
                        cell: GridCell::at(row, column),
                        align: Some((Align::Center, vertical)),
                        ..props
                    },
                );
                self.tree.append(grid, node);
                self.nodes.items.push(Item::Widget(Rc::clone(&w)));
                if !state.enabled() {
                    self.nodes.inactive.push(node);
                }
                if let Some(pin) = state.pin() {
                    self.nodes.pins.push(match pinner {
                        Some(pinner) => Box::new(move || pinner(pin)),
                        None => Box::new(move || w.pin(Some(pin))),
                    });
                }
            }
        }
        Ok(())
    }

    /// A row of icon buttons, each with its name as its tooltip.
    fn toolbar(&mut self, parent: NodeId) -> Result<()> {
        let row = self.row(parent, space::SCALE[1]);
        for (icon, name) in [
            (Icon::Copy, tr("Copy")),
            (Icon::Search, tr("Search")),
            (Icon::Pause, tr("Pause")),
            (Icon::Play, tr("Play")),
            (Icon::Ellipsis, tr("More")),
        ] {
            let b = IconButton::new(self.cx, self.tree, icon, name, Variant::Ghost)?;
            self.nodes.tips.push((b.node(), name.to_owned()));
            self.live(row, b);
        }
        Ok(())
    }
}

/// A widget held in a table by its own [`Widget::pin`].
fn held<W: Widget + 'static>(w: W) -> Result<(Rc<dyn Widget>, Option<Pinner>)> {
    Ok((Rc::new(w), None))
}

fn range(min: f64, max: f64, value: f64, step: f64) -> Range {
    Range {
        min,
        max,
        value,
        step,
    }
}

/// A row of cards, side by side, as high as the highest.
fn side_by_side(b: &mut Builder, parent: NodeId) -> NodeId {
    b.stack(
        parent,
        Stack::row().gap(space::CARD_GAP).align(Align::Stretch),
        Props::default(),
    )
}

// ---------------------------------------------------------------- Pages

/// A column of cards, `flex` of a row's room.
fn pile(b: &mut Builder, parent: NodeId, flex: f32) -> NodeId {
    b.stack(
        parent,
        Stack::column().gap(space::CARD_GAP),
        Props::flex(flex),
    )
}

fn buttons(b: &mut Builder, page: NodeId) -> Result<()> {
    // A card for each kind, its states down it.
    let row = side_by_side(b, page);
    let kinds = [
        tr("Primary"),
        tr("Secondary"),
        tr("Ghost"),
        tr("Danger"),
        tr("Icon only"),
    ];
    for (k, name) in kinds.into_iter().enumerate() {
        let card = b.card(row, name, None, 1.0)?;
        b.table(card, &[], &[""], None, |b, _, state| button_of(b, k, state))?;
    }
    buttons_below(b, page)
}

fn button_of(b: &mut Builder, k: usize, state: State) -> Result<(Rc<dyn Widget>, Option<Pinner>)> {
    let w = match k {
        0 => Button::new(b.cx, b.tree, tr("Save"), Variant::Primary)?,
        1 => Button::new(b.cx, b.tree, tr("Cancel"), Variant::Secondary)?,
        2 => Button::new(b.cx, b.tree, tr("Details"), Variant::Ghost)?,
        3 => Button::new(b.cx, b.tree, tr("Delete"), Variant::Danger)?,
        _ => IconButton::new(b.cx, b.tree, Icon::Copy, tr("Copy"), Variant::Ghost)?,
    };
    w.set_enabled(state.enabled())?;
    held(w)
}

fn buttons_below(b: &mut Builder, page: NodeId) -> Result<()> {
    let below = side_by_side(b, page);
    let sizes = b.card(below, tr("Sizes"), None, 1.0)?;
    // A column for each button, so that the two sizes line up.
    let grid = b.tree.add(
        Kind::Grid(Grid::new(vec![Track::Auto; 4]).gaps(space::SCALE[3], space::SCALE[4])),
        Props::aligned(Align::Start, Align::Start),
    );
    b.tree.append(sizes, grid);
    for (r, (caption, large)) in [(tr("Large"), true), (tr("Small"), false)]
        .into_iter()
        .enumerate()
    {
        // The caption as far from the buttons as in a table.
        let room = b.tree.add(
            Kind::Padding(Insets {
                start: 0.0,
                top: 0.0,
                end: space::SCALE[6] - space::SCALE[3],
                bottom: 0.0,
            }),
            Props {
                cell: GridCell::at(r, 0),
                align: Some((Align::Start, Align::Center)),
                ..Props::default()
            },
        );
        b.tree.append(grid, room);
        b.caption(room, caption);
        let size = |w: Button| if large { w.large() } else { w };
        let go = size(Button::new(b.cx, b.tree, tr("Continue"), Variant::Primary)?.arrow());
        let copy =
            size(Button::new(b.cx, b.tree, tr("Copy"), Variant::Secondary)?.icon(Icon::Copy));
        let search = size(IconButton::new(
            b.cx,
            b.tree,
            Icon::Search,
            tr("Search"),
            Variant::Secondary,
        )?);
        b.nodes.tips.push((search.node(), tr("Search").to_owned()));
        // Each with its size: the two rows' buttons are otherwise the same.
        for (w, name) in [
            (&go, tr("Continue")),
            (&copy, tr("Copy")),
            (&search, tr("Search")),
        ] {
            let named = trf("{}, {}", &[&name, &caption]);
            b.nodes.named.push((w.node(), named));
        }
        for (c, w) in [go, copy, search].into_iter().enumerate() {
            let props = b.tree.props(w.node());
            b.tree.set_props(
                w.node(),
                Props {
                    cell: GridCell::at(r, c + 1),
                    ..props
                },
            );
            b.live(grid, w);
        }
    }
    // An icon button of each kind under its name, as the tables above
    // name their columns (the Labels page shows their names following the
    // pointer in tooltips).
    let icons = b.card(below, tr("Icon buttons"), None, 1.0)?;
    let grid = b.tree.add(
        Kind::Grid(Grid::new(vec![Track::Auto; 4]).gaps(space::SCALE[6], space::SCALE[3])),
        Props::aligned(Align::Start, Align::Start),
    );
    b.tree.append(icons, grid);
    for (c, (kind, icon, name, variant)) in [
        (tr("Primary"), Icon::Play, tr("Play"), Variant::Primary),
        (
            tr("Secondary"),
            Icon::Search,
            tr("Search"),
            Variant::Secondary,
        ),
        (tr("Ghost"), Icon::Copy, tr("Copy"), Variant::Ghost),
        (tr("Danger"), Icon::X, tr("Remove"), Variant::Danger),
    ]
    .into_iter()
    .enumerate()
    {
        b.cell(grid, kind, GridCell::at(0, c), Align::Center);
        let w = IconButton::new(b.cx, b.tree, icon, name, variant)?;
        b.nodes.tips.push((w.node(), name.to_owned()));
        let props = b.tree.props(w.node());
        b.tree.set_props(
            w.node(),
            Props {
                cell: GridCell::at(1, c),
                align: Some((Align::Center, Align::Center)),
                ..props
            },
        );
        b.live(grid, w);
    }
    Ok(())
}

fn choices(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    let states = b.card(row, tr("States"), None, 0.0)?;
    let groups = [
        (tr("Switch"), 2),
        (tr("Check box"), 3),
        (tr("Radio button"), 2),
    ];
    // A switch is on or off; a check box or a radio button is selected
    // or not (Windows' words for them, «محدد» in Arabic).
    let columns = [
        tr("Off"),
        tr("On"),
        tr("Not selected"),
        tr("Selected"),
        tr("Mixed"),
        tr("Not selected"),
        tr("Selected"),
    ];
    b.table(states, &groups, &columns, None, choice_of)?;
    let live = b.card(
        row,
        tr("Try it"),
        Some(tr(
            "Space changes each one; the arrow keys move the choice between radio buttons.",
        )),
        1.0,
    )?;
    let inside = b.column(live, space::SCALE[4]);
    live_switches(b, inside)?;
    live_boxes(b, inside)?;
    live_done(b, inside)?;
    live_radios(b, inside)
}

fn choice_of(b: &mut Builder, c: usize, state: State) -> Result<(Rc<dyn Widget>, Option<Pinner>)> {
    match c {
        0 | 1 => {
            let t = Toggle::new(b.cx, b.tree, "")?.on(c == 1);
            t.set_enabled(state.enabled())?;
            held(t)
        }
        2..=4 => {
            let checked = [Checked::Off, Checked::On, Checked::Mixed][c - 2];
            let k = Checkbox::new(b.cx, b.tree, "")?.checked(checked);
            k.set_enabled(state.enabled())?;
            held(k)
        }
        _ => {
            let g = RadioGroup::new(b.cx, b.tree, "", &[""], (c == 6).then_some(0))?;
            g.set_enabled(0, state.enabled())?;
            held(g)
        }
    }
}

/// A to-do's check box: struck through while it is done.
fn live_done(b: &mut Builder, parent: NodeId) -> Result<()> {
    let done = Checkbox::new(b.cx, b.tree, tr("Struck through once done"))?
        .checked(Checked::On)
        .struck(true);
    let me = done.clone();
    done.on_change(move |state| {
        let _ = me.set_struck(state == Checked::On);
    });
    b.live(parent, done);
    Ok(())
}

fn live_switches(b: &mut Builder, parent: NodeId) -> Result<()> {
    let switches = b.column(parent, 0.0);
    for (name, on) in [(tr("Start with Windows"), true), (tr("Quiet hours"), false)] {
        let t = Toggle::new(b.cx, b.tree, name)?.on(on);
        b.live(switches, t);
    }
    Ok(())
}

/// A check box over three: mixed while they differ.
fn live_boxes(b: &mut Builder, parent: NodeId) -> Result<()> {
    let boxes = b.column(parent, 0.0);
    let all = Checkbox::new(b.cx, b.tree, tr("All notifications"))?.checked(Checked::Mixed);
    b.live(boxes, all.clone());
    let indent = b.tree.add(
        Kind::Padding(Insets {
            start: MARK + LABEL_GAP,
            top: 0.0,
            end: 0.0,
            bottom: 0.0,
        }),
        Props::aligned(Align::Start, Align::Start),
    );
    b.tree.append(boxes, indent);
    let kids_column = b.column(indent, 0.0);
    let mut kids = Vec::new();
    for (name, on) in [
        (tr("Temperatures"), true),
        (tr("Updates"), false),
        (tr("Game mode"), true),
    ] {
        let state = if on { Checked::On } else { Checked::Off };
        let k = Checkbox::new(b.cx, b.tree, name)?.checked(state);
        b.live(kids_column, k.clone());
        kids.push(k);
    }
    let family = Rc::new(RefCell::new(Some((all.clone(), kids.clone()))));
    let f = Rc::clone(&family);
    all.on_change(move |state| {
        if let Some((_, kids)) = f.borrow().as_ref() {
            for k in kids {
                let _ = k.set_state(state);
            }
        }
    });
    for k in &kids {
        let f = Rc::clone(&family);
        k.on_change(move |_| {
            if let Some((all, kids)) = f.borrow().as_ref() {
                let on = kids.iter().filter(|k| k.state() == Checked::On).count();
                let state = match on {
                    0 => Checked::Off,
                    n if n == kids.len() => Checked::On,
                    _ => Checked::Mixed,
                };
                let _ = all.set_state(state);
            }
        });
    }
    b.nodes.cut.push(Box::new(move || {
        family.borrow_mut().take();
    }));
    Ok(())
}

fn live_radios(b: &mut Builder, parent: NodeId) -> Result<()> {
    let theme = b.column(parent, space::SCALE[1]);
    b.caption(theme, tr("Appearance"));
    let options = [tr("As in Windows"), tr("Dark"), tr("Light")];
    let g = RadioGroup::new(b.cx, b.tree, tr("Appearance"), &options, Some(0))?;
    b.live(theme, g);
    Ok(())
}

fn segments(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    let states = b.card(row, tr("States"), None, 0.0)?;
    let columns = [tr("Segmented control"), tr("Tabs"), tr("Section rail")];
    b.table(states, &[], &columns, None, segment_of)?;
    let live = b.card(
        row,
        tr("Try it"),
        Some(tr(
            "The arrow keys move between the items; Home and End go to the ends.",
        )),
        1.0,
    )?;
    let inside = b.column(live, space::SCALE[6]);
    let periods = [tr("Day"), tr("Week"), tr("Month")];
    let p = Segmented::new(b.cx, b.tree, tr("Period"), &periods, 1)?;
    b.live(inside, p);
    let sections = [tr("General"), tr("Appearance"), tr("Shortcuts")];
    let t = Tabs::new(b.cx, b.tree, tr("Sections"), &sections, 0)?;
    let panel = TabPanel::new(
        b.cx,
        b.tree,
        vec![
            tr("The language and starting with Windows"),
            tr("The theme, the accent colour and the motion"),
            tr("The keys that open each part of VANTA"),
        ],
    )?;
    let shown = panel.clone();
    t.on_change(move |i| {
        let _ = shown.choose(i);
    });
    b.live(inside, t);
    b.live(inside, panel);
    let rail = SectionRail::new(b.cx, b.tree, tr("On this page"), &sections, 0)?;
    b.live(inside, rail);
    Ok(())
}

/// What the try-it tabs choose between (WAI-ARIA's tab panel): a line for
/// each tab, the chosen one's shown under them.
#[derive(Clone)]
struct TabPanel(Rc<PanelInner>);

struct PanelInner {
    cx: Rc<Context>,
    node: NodeId,
    lines: Vec<&'static str>,
    chosen: Cell<usize>,
    root: ContainerVisual,
    drawing: RefCell<Option<Drawing>>,
}

impl TabPanel {
    /// `lines`, one per tab, the first shown; as large as the longest.
    fn new(cx: &Rc<Context>, tree: &mut Tree, lines: Vec<&'static str>) -> Result<Self> {
        let longest = lines
            .iter()
            .copied()
            .max_by(|a, b| {
                cx.measure(a, Style::BODY)
                    .total_cmp(&cx.measure(b, Style::BODY))
            })
            .unwrap_or_default();
        let node = tree.add(
            Kind::Leaf(cx.text.leaf(longest, Style::BODY, cx.para())),
            Props::default(),
        );
        Ok(Self(Rc::new(PanelInner {
            cx: Rc::clone(cx),
            node,
            lines,
            chosen: Cell::new(0),
            root: cx.ui.compositor().CreateContainerVisual()?,
            drawing: RefCell::default(),
        })))
    }

    /// Shows tab `i`'s line.
    fn choose(&self, i: usize) -> Result<()> {
        if self.0.chosen.replace(i) != i {
            if let Some(d) = self.0.drawing.borrow().as_ref() {
                d.repaint()?;
            }
        }
        Ok(())
    }
}

impl Widget for TabPanel {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        scene.show(tree, me.node, &me.root)?;
        let r = tree.frame(me.node);
        let weak = Rc::downgrade(&self.0);
        let drawing = Drawing::new(
            &me.cx,
            &me.root,
            (r.w, r.h),
            Box::new(move |dc, s| {
                let Some(me) = weak.upgrade() else {
                    return Ok(());
                };
                let line = me.lines[me.chosen.get()];
                me.cx
                    .text
                    .layout(line, Style::BODY, me.cx.para(), s.Width)?
                    .draw(dc, 0.0, 0.0, me.cx.colour(TEXT_SECONDARY))
            }),
        )?;
        *me.drawing.borrow_mut() = Some(drawing);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        if let Some(d) = self.0.drawing.borrow().as_ref() {
            let r = tree.frame(self.0.node);
            d.resize(&self.0.cx, (r.w, r.h))?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        out.push(Access::new(me.node, Role::Text, me.lines[me.chosen.get()]));
    }
}

/// The second item shows the state; disabled, all of them.
fn segment_of(b: &mut Builder, c: usize, state: State) -> Result<(Rc<dyn Widget>, Option<Pinner>)> {
    if c == 0 {
        let periods = [tr("Day"), tr("Week"), tr("Month")];
        let p = Segmented::new(b.cx, b.tree, tr("Period"), &periods, 0)?;
        for i in 0..periods.len() {
            p.set_enabled(i, state.enabled())?;
        }
        let held = p.clone();
        Ok((
            Rc::new(p),
            Some(Box::new(move |pin| held.pin_one(1, Some(pin))) as Pinner),
        ))
    } else if c == 1 {
        let sections = [tr("General"), tr("Appearance"), tr("Shortcuts")];
        let t = Tabs::new(b.cx, b.tree, tr("Sections"), &sections, 0)?;
        for i in 0..sections.len() {
            t.set_enabled(i, state.enabled())?;
        }
        let held = t.clone();
        Ok((
            Rc::new(t),
            Some(Box::new(move |pin| held.pin_one(1, Some(pin))) as Pinner),
        ))
    } else {
        let sections = [tr("General"), tr("Appearance"), tr("Shortcuts")];
        let r = SectionRail::new(b.cx, b.tree, tr("On this page"), &sections, 0)?;
        for i in 0..sections.len() {
            r.set_enabled(i, state.enabled())?;
        }
        let held = r.clone();
        Ok((
            Rc::new(r),
            Some(Box::new(move |pin| held.pin_one(1, Some(pin))) as Pinner),
        ))
    }
}

fn values(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    let states = b.card(row, tr("States"), None, 0.0)?;
    let columns = [tr("Slider"), tr("Range slider"), tr("Stepper")];
    // The pressed row has room for the value over the thumb.
    b.table(states, &[], &columns, Some((State::Press, 64.0)), value_of)?;
    let live = b.card(
        row,
        tr("Try it"),
        Some(tr(
            "Drag, press, or use the arrow keys. A double click puts the volume back.",
        )),
        1.0,
    )?;
    // Each caption sits with the control it names, farther from the others.
    let inside = b.column(live, space::SCALE[5]);
    let volume = b.column(inside, space::SCALE[1]);
    b.caption(volume, tr("Volume"));
    let s = Slider::new(b.cx, b.tree, tr("Volume"), range(0.0, 100.0, 50.0, 10.0))?
        .width(b.tree, SLIDER_LIVE)
        .ticks()
        .default_value(50.0);
    b.live(volume, s);
    let temperatures = b.column(inside, space::SCALE[1]);
    b.caption(temperatures, tr("Temperature range"));
    let names = [tr("From"), tr("To")];
    let s = RangeSlider::new(
        b.cx,
        b.tree,
        names,
        range(20.0, 90.0, 0.0, 5.0),
        [40.0, 75.0],
    )?
    .width(b.tree, SLIDER_LIVE)
    .format(|v| format!("{v:.0}°"));
    b.live(temperatures, s);
    let fans = b.column(inside, space::SCALE[1]);
    b.caption(fans, tr("Fans"));
    let s = Stepper::new(b.cx, b.tree, tr("Fans"), range(0.0, 8.0, 3.0, 1.0))?;
    b.live(fans, s);
    slides(b, page)
}

/// Slide to confirm (`02` §5), as "Reset everything" has it, in each of
/// its states side by side: the one at rest takes input, the others are
/// held so. Pressed has no look of its own: a drag moves the thumb, and
/// the track stays where it is.
fn slides(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    let card = b.card(row, tr("Slide to confirm"), None, 1.0)?;
    let states = [State::Rest, State::Hover, State::Focus, State::Disabled];
    let grid = b.tree.add(
        Kind::Grid(
            Grid::new(vec![Track::Auto; states.len()]).gaps(space::SCALE[6], space::SCALE[3]),
        ),
        Props::aligned(Align::Start, Align::Start),
    );
    b.tree.append(card, grid);
    for (c, state) in states.into_iter().enumerate() {
        b.cell(grid, state.name(), GridCell::at(0, c), Align::Start);
        let w = SlideConfirm::new(
            b.cx,
            b.tree,
            tr("Reset everything"),
            tr("Slide to reset"),
            tr("Confirmed"),
        )?;
        w.set_enabled(state.enabled())?;
        let node = w.node();
        let props = b.tree.props(node);
        b.tree.set_props(
            node,
            Props {
                cell: GridCell::at(1, c),
                ..props
            },
        );
        if state == State::Rest {
            b.live(grid, w);
            continue;
        }
        b.tree.append(grid, node);
        let w: Rc<dyn Widget> = Rc::new(w);
        b.nodes.items.push(Item::Widget(Rc::clone(&w)));
        if !state.enabled() {
            b.nodes.inactive.push(node);
        }
        if let Some(pin) = state.pin() {
            b.nodes.pins.push(Box::new(move || w.pin(Some(pin))));
        }
    }
    Ok(())
}

fn value_of(b: &mut Builder, c: usize, state: State) -> Result<(Rc<dyn Widget>, Option<Pinner>)> {
    match c {
        0 => {
            let s = Slider::new(b.cx, b.tree, tr("Volume"), range(0.0, 100.0, 40.0, 1.0))?
                .width(b.tree, SLIDER);
            s.set_enabled(state.enabled())?;
            held(s)
        }
        1 => {
            let names = [tr("Lowest"), tr("Highest")];
            let s = RangeSlider::new(
                b.cx,
                b.tree,
                names,
                range(0.0, 100.0, 0.0, 1.0),
                [30.0, 70.0],
            )?
            .width(b.tree, SLIDER);
            s.set_enabled(state.enabled())?;
            held(s)
        }
        _ => {
            let s = Stepper::new(b.cx, b.tree, tr("Fans"), range(0.0, 8.0, 3.0, 1.0))?;
            s.set_enabled(state.enabled())?;
            // Hovered and pressed are its + button's: the rest of it only
            // shows the pointer is over it.
            s.pin_more();
            held(s)
        }
    }
}

fn progress(b: &mut Builder, page: NodeId) -> Result<()> {
    // Three columns for both rows: the bottom cards keep to the top ones'
    // edges (the try-it card spans two).
    let grid = b.tree.add(
        Kind::Grid(Grid::new(vec![Track::Flex(1.0); 3]).gaps(space::CARD_GAP, space::CARD_GAP)),
        Props::default(),
    );
    b.tree.append(page, grid);
    let bars = b.card_at(grid, GridCell::at(0, 0), tr("Bars"), None)?;
    let rows = b.rows(bars, &[tr("Determinate"), tr("Indeterminate")]);
    as_tall_as_a_ring(b, &rows);
    let values = b.column(rows[0], space::SCALE[3]);
    for v in [0.25, 0.6, 1.0] {
        let bar = ProgressBar::new(b.cx, b.tree, tr("Copying"), Some(v))?.width(b.tree, SLIDER);
        b.still(values, bar);
    }
    let bar = ProgressBar::new(b.cx, b.tree, tr("Copying"), None)?.width(b.tree, SLIDER);
    b.still(rows[1], bar);

    let rings = b.card_at(grid, GridCell::at(0, 1), tr("Rings"), None)?;
    let rows = b.rows(rings, &[tr("Determinate"), tr("Indeterminate")]);
    as_tall_as_a_ring(b, &rows);
    // One value at both sizes, as the spinners are shown.
    for (row, value) in rows.into_iter().zip([Some(0.75), None]) {
        for size in SIZES {
            let ring = ProgressRing::new(b.cx, b.tree, tr("Copying"), size, value)?;
            b.still(row, ring);
        }
    }

    let spinners = b.card_at(grid, GridCell::at(0, 2), tr("Spinners"), None)?;
    let rows = b.rows(spinners, &[tr("Dot globe"), tr("Arc rings")]);
    as_tall_as_a_ring(b, &rows);
    for (row, spin) in rows.into_iter().zip([Spin::Globe, Spin::Arcs]) {
        for size in SIZES {
            let s = Spinner::new(b.cx, b.tree, tr("Loading"), spin, size)?.at_once();
            b.still(row, s);
        }
    }

    // A list of two coming in: the first block says so to assistive
    // technology, once.
    let skeletons = b.card_at(grid, GridCell::at(1, 0), tr("Placeholders"), None)?;
    let list = b.column(skeletons, space::SCALE[4]);
    for (i, widths) in [[200.0, 140.0], [170.0, 110.0]].into_iter().enumerate() {
        let row = b.row(list, space::SCALE[4]);
        let round = Skeleton::new(b.cx, b.tree, Size::new(SIZES[1], SIZES[1]), SIZES[0])?;
        if i == 0 {
            b.live(row, round.named(tr("Loading the list")));
        } else {
            b.still(row, round);
        }
        let lines = b.column(row, space::SCALE[2]);
        for w in widths {
            let line = Skeleton::new(b.cx, b.tree, Size::new(w, 12.0), radius::XS)?;
            b.still(lines, line);
        }
    }

    let live = b.card_at(
        grid,
        GridCell::at(1, 1).span(1, 2),
        tr("Try it"),
        Some(&trf(
            "Drag the slider: the bar and the ring follow. Press “Load”: a spinner shows only when the wait lasts more than {} s.",
            &[&0.4],
        )),
    )?;
    let row = b.row(live, space::SCALE[6]);
    let bar = ProgressBar::new(b.cx, b.tree, tr("Copying"), Some(0.4))?.width(b.tree, SLIDER);
    let ring = ProgressRing::new(b.cx, b.tree, tr("Copying"), 40.0, Some(0.4))?;
    let slider = Slider::new(b.cx, b.tree, tr("Progress"), range(0.0, 100.0, 40.0, 5.0))?
        .width(b.tree, SLIDER);
    let (to_bar, to_ring) = (bar.clone(), ring.clone());
    slider.on_change(move |v| {
        let _ = to_bar.set_value(Some(v / 100.0));
        let _ = to_ring.set_value(Some(v / 100.0));
    });
    b.live(row, slider);
    b.live(row, bar);
    b.live(row, ring);
    let wait = b.row(live, space::SCALE[3]);
    let load = Button::new(b.cx, b.tree, tr("Load"), Variant::Secondary)?;
    let spinner = Spinner::new(b.cx, b.tree, tr("Loading"), Spin::Globe, 20.0)?;
    let (ui, s) = (Rc::clone(&b.cx.ui), spinner.clone());
    // Each press waits its whole time: an earlier press's end does not cut
    // a later one short.
    let presses = Rc::new(Cell::new(0_u64));
    load.on_invoke(move || {
        let n = presses.get() + 1;
        presses.set(n);
        let _ = s.start();
        let (s, presses) = (s.clone(), Rc::clone(&presses));
        let _ = ui.after(WAIT, move || {
            if presses.get() == n {
                let _ = s.stop();
            }
        });
    });
    b.live(wait, load);
    b.live(wait, spinner);
    Ok(())
}

fn labels(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    let left = pile(b, row, 1.0);
    let badges = b.card(left, tr("Badges"), None, 0.0)?;
    let line = b.row(badges, space::SCALE[2]);
    for (text, tone) in [
        (tr("Draft"), Tone::Neutral),
        (tr("New"), Tone::Accent),
        (tr("Running"), Tone::Ok),
        (tr("Hot"), Tone::Warn),
        (tr("Failed"), Tone::Danger),
        (tr("Beta"), Tone::Info),
    ] {
        let badge = Badge::new(b.cx, b.tree, text, tone)?;
        b.still(line, badge);
    }
    // A note beside them: outlined.
    let note = Badge::new(b.cx, b.tree, tr("After a restart"), Tone::Neutral)?.outlined();
    b.still(line, note);
    let keys = b.card(left, tr("Key caps"), None, 0.0)?;
    let line = b.row(keys, space::SCALE[2]);
    for key in ["Ctrl", "Shift", "Alt", "Tab", "Esc", "F11"] {
        let cap = KeyCap::new(b.cx, b.tree, key)?;
        b.still(line, cap);
    }
    // The last card takes what is left of the column's height.
    let tips = b.card(
        left,
        tr("Tooltips"),
        Some(tr(
            "Rest on one, or reach it with Tab, to see its name; move to the next and the name follows.",
        )),
        1.0,
    )?;
    b.toolbar(tips)?;

    let chips = b.card(
        row,
        tr("Chips"),
        Some(tr("A click or Space selects a filter chip or clears it.")),
        1.0,
    )?;
    b.table(
        chips,
        &[],
        &[tr("Not selected"), tr("Selected")],
        None,
        |b, c, state| {
            let chip = Chip::new(b.cx, b.tree, tr("Fans"))?.on(c == 1);
            chip.set_enabled(state.enabled())?;
            held(chip)
        },
    )?;
    // The caption sits with the row it names, farther from the table.
    let filtering = b.column(chips, space::SCALE[2]);
    b.caption(filtering, tr("Filters"));
    let filters = FilterChips::new(
        b.cx,
        b.tree,
        tr("Filters"),
        &[
            tr("Processor"),
            tr("Graphics card"),
            tr("Fans"),
            tr("Storage"),
        ],
        &[true, false, true, false],
    )?
    .wrap(b.tree);
    b.live(filtering, filters);
    Ok(())
}

fn settings(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    let left = b.stack(row, Stack::column().gap(space::SCALE[3]), Props::flex(1.0));
    general_group(b, left)?;
    advanced(b, left)?;
    conflicts_group(b, left)?;
    let right = b.stack(row, Stack::column().gap(space::SCALE[3]), Props::flex(1.0));
    states_group(b, right)?;
    disclosure_states(b, right)
}

fn general_group(b: &mut Builder, parent: NodeId) -> Result<()> {
    b.label(parent, tr("General"), Style::BODY_STRONG, TEXT_PRIMARY);
    let shortcuts = SettingRow::new(
        b.cx,
        b.tree,
        Some(Icon::Keyboard),
        tr("Shortcuts"),
        Some(tr("The keys that open each part of VANTA")),
        Trailing::Chevron,
    )?;
    let on = Toggle::new(b.cx, b.tree, "")?.on(true);
    let start = SettingRow::new(
        b.cx,
        b.tree,
        Some(Icon::Play),
        tr("Start with Windows"),
        Some(tr("VANTA starts beside the clock when you sign in")),
        Trailing::Toggle(on),
    )?;
    let off = Toggle::new(b.cx, b.tree, "")?;
    let mic = SettingRow::new(
        b.cx,
        b.tree,
        Some(Icon::Mic),
        tr("Microphone check"),
        None,
        Trailing::Toggle(off),
    )?;
    let search = SettingRow::new(
        b.cx,
        b.tree,
        Some(Icon::Search),
        tr("Search the settings"),
        Some(tr("Comes in a later version")),
        Trailing::Chevron,
    )?;
    search.set_enabled(false)?;
    // A caption that wraps, with badges beside the switch (the Tweaks
    // page's rows).
    let game = Toggle::new(b.cx, b.tree, "")?.on(true);
    let badges = b.tree.add(
        Kind::Stack(Stack::row().gap(space::SCALE[1]).align(Align::Center)),
        Props::default(),
    );
    // Shown after the group, over the row's plate.
    let mut shown = Vec::new();
    for (text, tone, note) in [
        (tr("Safe"), Tone::Ok, false),
        (tr("After a restart"), Tone::Neutral, true),
        (tr("Applied"), Tone::Accent, false),
    ] {
        let badge = Badge::new(b.cx, b.tree, text, tone)?;
        let badge = if note { badge.outlined() } else { badge };
        b.tree.append(badges, badge.node());
        shown.push(badge);
    }
    let game = SettingRow::new(
        b.cx,
        b.tree,
        Some(Icon::Gamepad2),
        tr("Game Mode"),
        Some(tr(
            "Windows puts the game first: fewer background tasks and updates while you play.",
        )),
        Trailing::Toggle(game),
    )?
    .wrap(b.tree)
    .beside(b.tree, badges);
    let group = SettingGroup::new(
        b.cx,
        b.tree,
        tr("General"),
        vec![shortcuts, start, game, mic, search],
    )?;
    let group_node = group.node();
    b.nodes.items.push(Item::Widget(Rc::new(group.clone())));
    b.nodes.live.push(Rc::new(group));
    b.tree.append(parent, group_node);
    for badge in shown {
        b.nodes.items.push(Item::Widget(Rc::new(badge)));
    }
    Ok(())
}

/// Rows with a conflict's note (`07` P0): one that leads to the other
/// option, and a switch greyed out with the reason, whose other option
/// has no row here (no Fix).
fn conflicts_group(b: &mut Builder, parent: NodeId) -> Result<()> {
    b.label(parent, tr("Conflicts"), Style::BODY_STRONG, TEXT_PRIMARY);
    let note = |name: &str, says: &str| Note {
        level: Level::Warn,
        text: trf("Conflicts with “{}”. {}", &[&tr(name), &tr(says)]),
    };
    let on = Toggle::new(b.cx, b.tree, "")?.on(true);
    let panel = SettingRow::new(
        b.cx,
        b.tree,
        None,
        tr("Widgets panel"),
        None,
        Trailing::Toggle(on),
    )?
    .noted(
        b.tree,
        Some((
            tr("Fix"),
            &trf("{}, {}", &[&tr("Fix"), &tr("Widgets panel")]),
        )),
    )?;
    panel.set_note(
        b.tree,
        Some(note(
            "The overlay's place",
            "The overlay stands on the side the widgets panel opens on and covers part of it. Move the overlay.",
        )),
        true,
    )?;
    let off = Toggle::new(b.cx, b.tree, "")?;
    let clock = SettingRow::new(
        b.cx,
        b.tree,
        None,
        tr("Without the VANTA bar"),
        None,
        Trailing::Toggle(off),
    )?
    .noted(
        b.tree,
        Some((
            tr("Fix"),
            &trf("{}, {}", &[&tr("Fix"), &tr("Without the VANTA bar")]),
        )),
    )?;
    clock.set_note(
        b.tree,
        Some(note(
            "The overlay's place",
            "Both stand on the same part of the screen's edge and cover each other. Move one of them.",
        )),
        false,
    )?;
    clock.set_enabled(false)?;
    let group = SettingGroup::new(b.cx, b.tree, tr("Conflicts"), vec![panel, clock])?;
    let group_node = group.node();
    b.nodes.items.push(Item::Widget(Rc::new(group.clone())));
    b.nodes.live.push(Rc::new(group));
    b.tree.append(parent, group_node);
    Ok(())
}

fn advanced(b: &mut Builder, parent: NodeId) -> Result<()> {
    let advanced = Disclosure::new(b.cx, b.tree, tr("Advanced"), false)?;
    let content = advanced.content();
    b.nodes.items.push(Item::Widget(Rc::new(advanced.clone())));
    b.nodes.live.push(Rc::new(advanced.clone()));
    b.nodes.disclosures.push(advanced.clone());
    b.tree.append(parent, advanced.node());
    let boxes = b.column(content, 0.0);
    for (name, on) in [
        (tr("Keep a log file"), false),
        (tr("Show the redraw counter"), true),
    ] {
        let state = if on { Checked::On } else { Checked::Off };
        let k = Checkbox::new(b.cx, b.tree, name)?.checked(state);
        b.live(boxes, k);
    }
    Ok(())
}

fn states_group(b: &mut Builder, parent: NodeId) -> Result<()> {
    b.label(parent, tr("States"), Style::BODY_STRONG, TEXT_PRIMARY);
    let mut rows = Vec::new();
    for state in State::ALL {
        let row = SettingRow::new(b.cx, b.tree, None, state.name(), None, Trailing::Chevron)?;
        row.set_enabled(state.enabled())?;
        if let Some(pin) = state.pin() {
            let held = row.clone();
            b.nodes.pins.push(Box::new(move || held.pin(Some(pin))));
        }
        rows.push(row);
    }
    let group = SettingGroup::new(b.cx, b.tree, tr("States"), rows)?;
    b.tree.append(parent, group.node());
    b.nodes.items.push(Item::Widget(Rc::new(group)));
    Ok(())
}

/// What folds away, its title in each state.
fn disclosure_states(b: &mut Builder, parent: NodeId) -> Result<()> {
    b.label(parent, tr("Advanced"), Style::BODY_STRONG, TEXT_PRIMARY);
    let column = b.stack(
        parent,
        Stack::column().gap(space::SCALE[2]),
        Props::default(),
    );
    for state in State::ALL {
        let d = Disclosure::new(b.cx, b.tree, state.name(), false)?;
        d.set_enabled(state.enabled())?;
        if let Some(pin) = state.pin() {
            let held = d.clone();
            b.nodes.pins.push(Box::new(move || held.pin(Some(pin))));
        }
        b.tree.append(column, d.node());
        b.nodes.items.push(Item::Widget(Rc::new(d)));
    }
    Ok(())
}

fn messages(b: &mut Builder, page: NodeId) -> Result<()> {
    let banners = b.stack(page, Stack::column().gap(space::SCALE[3]), Props::default());
    for (tone, text, action) in [
        (
            Tone::Info,
            tr("A new version of VANTA is ready to install."),
            Some(tr("Install")),
        ),
        (Tone::Ok, tr("Every fan answers."), None),
        (
            Tone::Warn,
            tr("The graphics card is at 86°C, so its fans run at full speed."),
            None,
        ),
        (
            Tone::Danger,
            tr("The fan service stopped. VANTA can start it again."),
            Some(tr("Start it")),
        ),
    ] {
        let banner = Banner::new(b.cx, b.tree, tone, text, action)?;
        let node = banner.node();
        b.nodes.items.push(Item::Widget(Rc::new(banner.clone())));
        b.nodes.live.push(Rc::new(banner));
        b.tree.append(banners, node);
    }
    let empty = b.card(page, tr("Nothing yet"), None, 0.0)?;
    let state = EmptyState::new(
        b.cx,
        b.tree,
        Icon::Gamepad2,
        tr("No game profiles yet, so every game runs with the same fan and power settings."),
        tr("Add a profile"),
    )?;
    let node = state.node();
    b.nodes.items.push(Item::Widget(Rc::new(state.clone())));
    b.nodes.live.push(Rc::new(state));
    b.put(empty, node, (Align::Center, Align::Center));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::keep_last_words;

    #[test]
    fn a_hint_never_leaves_one_word_alone() {
        assert_eq!(
            keep_last_words("Home and End go to the ends."),
            "Home and End go to the\u{a0}ends."
        );
        assert_eq!(keep_last_words("Space changes it."), "Space changes it.");
        assert_eq!(
            keep_last_words("تنقلك الأسهم بين العناصر"),
            "تنقلك الأسهم بين\u{a0}العناصر"
        );
    }
}
