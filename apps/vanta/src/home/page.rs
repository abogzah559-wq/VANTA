//! A page of the settings window (`02` §8): a scroll view filling the room
//! beside the sidebar under the title bar; in it, the page gutter around
//! what the page has, centred: the header (the title in `display`, the
//! description under it in `body`, `text.secondary`), then the page's
//! groups, in as many columns of at most [`PAGE_MAX`] as the window has room
//! for and the page has groups for ([`columns`], [`Frame::fit`]).
//!
//! A page with a live preview ([`Frame::stage`], `02` §8) keeps its header
//! and a `PreviewStage` in view above the scroll view: only the groups
//! scroll. A page of more than seven groups has a section rail
//! ([`Frame::rail`], `02` §8) on the stage's trailing side, in view with
//! it.
//!
//! It comes and goes as `02` §8 says ([`Frame::come`], [`Frame::go`]): the
//! page and all it holds sit in one container, which fades and rises.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use vanta_ui::layout::{
    Align, Columns, GridCell, Insets, Justify, Kind, Leaf, NodeId, Props, Size, Stack, Tree,
};
use vanta_ui::motion::Animated;
use vanta_ui::scene::Scene;
use vanta_ui::surface::ui_color;
use vanta_ui::text::Style;
use vanta_ui::tokens::widget::STAGE_WIDTH;
use vanta_ui::tokens::{space, LINE_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::SectionRail;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::{Context, Widget};
use windows::core::{Interface, Result};
use windows::UI::Composition::{ContainerVisual, SpriteVisual};
use windows_numerics::{Vector2, Vector3};

use super::pages::Page;
use super::tokens::{COLUMN_MIN, PAGE_COLUMNS, PAGE_MAX};
use crate::i18n::tr;

/// A page's groups, `gap` apart, in as many columns as there is room for.
pub fn columns(gap: f32) -> Kind {
    Kind::Columns(Columns {
        least: COLUMN_MIN,
        largest: PAGE_MAX,
        most: PAGE_COLUMNS,
        column_gap: space::SCALE[6],
        row_gap: gap,
    })
}

/// The cell of what is over all of them: what comes after it is under it.
const WHOLE: GridCell = GridCell::at(0, 0).span(1, PAGE_COLUMNS);

/// `node`, among a page's groups, is over all its columns.
pub fn over_all(tree: &mut Tree, node: NodeId) {
    let props = tree.props(node);
    tree.set_props(
        node,
        Props {
            cell: WHOLE,
            ..props
        },
    );
}

/// How many columns what is in `node` can be in.
fn can_be_in(tree: &Tree, node: NodeId) -> usize {
    if !matches!(tree.kind(node), Kind::Columns(_)) {
        return 1;
    }
    let all = tree.children(node);
    let own = all.iter().filter(|c| tree.props(**c).cell != WHOLE).count();
    let within = all.iter().map(|c| can_be_in(tree, *c)).max();
    own.max(within.unwrap_or(1)).clamp(1, PAGE_COLUMNS)
}

/// The width of `count` of them at their widest.
fn widest(count: usize) -> f32 {
    PAGE_MAX * count as f32 + space::SCALE[6] * (count - 1) as f32
}

/// A page (see the module). Cloning gives another handle to the same one.
#[derive(Clone)]
pub struct Frame(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    node: NodeId,
    scroll: ScrollView,
    /// The header: moved above the scroll view with a stage.
    header: NodeId,
    groups: NodeId,
    /// What is only as wide as the page's columns are.
    wide: RefCell<Vec<NodeId>>,
    title: Label,
    description: Label,
    /// Placed by the scene; what the page holds is in `holds`, which
    /// fades and rises.
    root: ContainerVisual,
    holds: ContainerVisual,
    moves: RefCell<Option<Animated>>,
    /// The row the stage is in, once it has one.
    stage_row: Cell<Option<NodeId>>,
}

impl Frame {
    /// The page `page`, made into `b` (its node is in no tree yet). Its
    /// widgets are shown after it.
    pub fn new(b: &mut Builder, page: &Page) -> Result<Self> {
        let cx = Rc::clone(b.cx());
        let tree = b.tree();
        let fill = || Props::aligned(Align::Stretch, Align::Stretch);
        let node = tree.add(Kind::Overlay, fill());
        // The column takes the row's width up to its maximum; the row
        // centres it.
        let column = tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[6]).align(Align::Stretch)),
            Props {
                flex: 1.0,
                max: Size::new(PAGE_MAX, f32::INFINITY),
                ..Props::default()
            },
        );
        let row = tree.add(
            Kind::Stack(Stack::row().justify(Justify::Center).align(Align::Start)),
            Props::default(),
        );
        tree.append(row, column);
        let gutter = tree.add(
            Kind::Padding(Insets::all(space::PAGE_GUTTER)),
            Props::default(),
        );
        tree.append(gutter, row);
        let scroll = ScrollView::new(&cx, tree, gutter, tr(page.title))?;
        tree.append(node, scroll.node());
        let header = tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[1]).align(Align::Start)),
            Props::default(),
        );
        tree.append(column, header);
        let title = Label::new(&cx, tree, tr(page.title), Style::DISPLAY, TEXT_PRIMARY).heading();
        tree.append(header, title.node());
        let description = Label::new(&cx, tree, tr(page.description), Style::BODY, TEXT_SECONDARY);
        tree.append(header, description.node());
        let groups = tree.add(columns(space::CARD_GAP), Props::default());
        tree.append(column, groups);
        let c = cx.ui.compositor();
        let root = c.CreateContainerVisual()?;
        let holds = c.CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&holds)?;
        let me = Self(Rc::new(Inner {
            cx,
            node,
            scroll: scroll.clone(),
            header,
            groups,
            wide: RefCell::new(vec![column]),
            title: title.clone(),
            description: description.clone(),
            root,
            holds,
            moves: RefCell::default(),
            stage_row: Cell::new(None),
        }));
        b.still(me.clone());
        b.live(scroll);
        b.still(title);
        b.still(description);
        Ok(me)
    }

    /// Its scroll view.
    pub fn scroll(&self) -> &ScrollView {
        &self.0.scroll
    }

    /// Where the page's groups go.
    pub fn groups(&self) -> NodeId {
        self.0.groups
    }

    /// The page has all its groups: it is as wide as they can use, and no
    /// wider, so that its title begins where they do.
    pub fn fit(&self, tree: &mut Tree) {
        // A page's own columns have the width of all of them.
        for node in tree.children(self.0.groups).to_vec() {
            if matches!(tree.kind(node), Kind::Columns(_)) {
                over_all(tree, node);
            }
        }
        self.fit_for(tree, can_be_in(tree, self.0.groups));
    }

    /// What it holds is one, and as wide as the page can be.
    pub fn fit_whole(&self, tree: &mut Tree) {
        for node in tree.children(self.0.groups).to_vec() {
            over_all(tree, node);
        }
        self.fit_for(tree, PAGE_COLUMNS);
    }

    fn fit_for(&self, tree: &mut Tree, count: usize) {
        for node in self.0.wide.borrow().iter() {
            let props = tree.props(*node);
            let max = Size::new(widest(count), f32::INFINITY);
            tree.set_props(*node, Props { max, ..props });
        }
    }

    /// Gives the page a `PreviewStage` (`02` §8), first under its header,
    /// both kept in view while the groups scroll under them: the header
    /// leaves the scroll view for a band above it, as wide as the column
    /// and in the same gutter, the stage centred in it at most
    /// [`STAGE_WIDTH`] wide.
    pub fn stage(&self, b: &mut Builder, name: &str) -> Result<PreviewStage> {
        let cx = Rc::clone(b.cx());
        let me = &self.0;
        let stage = PreviewStage::new(&cx, b.tree(), name)?;
        let tree = b.tree();
        tree.detach(me.header);
        tree.detach(me.scroll.node());
        tree.set_kind(
            me.node,
            Kind::Stack(Stack::column().gap(0.0).align(Align::Stretch)),
        );
        let column = tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[6]).align(Align::Stretch)),
            Props {
                flex: 1.0,
                max: Size::new(PAGE_MAX, f32::INFINITY),
                ..Props::default()
            },
        );
        let row = tree.add(
            Kind::Stack(Stack::row().justify(Justify::Center).align(Align::Start)),
            Props::default(),
        );
        tree.append(row, column);
        let band = tree.add(
            Kind::Padding(Insets {
                start: space::PAGE_GUTTER,
                top: space::PAGE_GUTTER,
                end: space::PAGE_GUTTER,
                bottom: 0.0,
            }),
            Props::default(),
        );
        tree.append(band, row);
        tree.append(column, me.header);
        me.wide.borrow_mut().push(column);
        // The stage and its rail stay near each other.
        let middle = tree.add(
            Kind::Stack(Stack::row().justify(Justify::Center).align(Align::Start)),
            Props::default(),
        );
        let holds = tree.add(
            Kind::Stack(Stack::row().justify(Justify::Center).align(Align::Start)),
            Props {
                flex: 1.0,
                max: Size::new(PAGE_MAX, f32::INFINITY),
                ..Props::default()
            },
        );
        tree.append(middle, holds);
        tree.set_props(
            stage.node(),
            Props {
                flex: 1.0,
                max: Size::new(STAGE_WIDTH, f32::INFINITY),
                ..Props::default()
            },
        );
        tree.append(holds, stage.node());
        tree.append(column, middle);
        me.stage_row.set(Some(holds));
        tree.append(me.node, band);
        tree.set_props(me.scroll.node(), Props::flex(1.0));
        tree.append(me.node, me.scroll.node());
        b.live(stage.clone());
        Ok(stage)
    }

    /// Gives the page a section rail (`02` §8) beside its stage, on its
    /// trailing side, the stage still centred: an item for each section
    /// of `sections` (its name, and its title's node in the groups), in
    /// order. Choosing an item scrolls its section's title to the top of
    /// the view; scrolling marks the section in view, the one whose title
    /// is the lowest above the view's upper third, the first of those beside
    /// each other (the one chosen while the view stays where choosing it put
    /// it). Called after [`Frame::stage`].
    pub fn rail(
        &self,
        b: &mut Builder,
        name: &str,
        sections: &[(&str, NodeId)],
    ) -> Result<SectionRail> {
        let cx = Rc::clone(b.cx());
        let names: Vec<&str> = sections.iter().map(|&(n, _)| n).collect();
        let titles: Rc<[NodeId]> = sections.iter().map(|&(_, t)| t).collect();
        let rail = SectionRail::new(&cx, b.tree(), name, &names, 0)?;
        if let Some(row) = self.0.stage_row.get() {
            let tree = b.tree();
            tree.set_kind(
                row,
                Kind::Stack(
                    Stack::row()
                        .gap(space::SCALE[6])
                        .justify(Justify::SpaceBetween)
                        .align(Align::Start),
                ),
            );
            // As wide as the rail before the stage, so it stays centred.
            let width = tree
                .desired(rail.node(), Size::new(f32::INFINITY, f32::INFINITY))
                .w;
            let before = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(width, 0.0))),
                Props::default(),
            );
            tree.insert(row, 0, before);
            tree.append(row, rail.node());
        }
        let scroll = self.0.scroll.clone();
        // Where choosing an item put the view, while it is still there.
        let chosen: Rc<Cell<Option<(usize, f32)>>> = Rc::default();
        rail.on_change({
            let (cx, scroll, titles, chosen) = (
                Rc::clone(&cx),
                scroll.clone(),
                Rc::clone(&titles),
                Rc::clone(&chosen),
            );
            move |i| {
                let (scroll, titles, chosen) =
                    (scroll.clone(), Rc::clone(&titles), Rc::clone(&chosen));
                cx.change_tree(move |tree| {
                    let Some(&title) = titles.get(i) else {
                        return;
                    };
                    let node = scroll.scroll_node();
                    let s = tree.scroll(node);
                    let room = (s.extent.h - s.viewport.h).max(0.0);
                    let y = (tree.absolute(title).y - tree.absolute(node).y + s.offset.1)
                        .clamp(0.0, room);
                    chosen.set(Some((i, y)));
                    scroll.scroll_to((s.offset.0, y), true);
                });
            }
        });
        scroll.on_scroll({
            // The view's node, not the view: the view keeps this handler,
            // and the two would keep each other and the whole UI.
            let (cx, rail, node) = (Rc::clone(&cx), rail.downgrade(), scroll.scroll_node());
            move |y| {
                if let Some((_, at)) = chosen.get() {
                    if (at - y).abs() < 0.5 {
                        return;
                    }
                    chosen.set(None);
                }
                let (rail, titles) = (rail.clone(), Rc::clone(&titles));
                cx.change_tree(move |tree| {
                    let Some(rail) = rail.upgrade() else {
                        return;
                    };
                    let s = tree.scroll(node);
                    let top = tree.absolute(node).y;
                    let line = s.viewport.h / 3.0;
                    let mut at = (0, f32::NEG_INFINITY);
                    for (i, &t) in titles.iter().enumerate() {
                        let y = tree.absolute(t).y - top;
                        // Two beside each other may be a pixel apart.
                        if y <= line && y > at.1 + 1.0 {
                            at = (i, y);
                        }
                    }
                    let at = at.0;
                    if at != rail.selected() {
                        if let Err(e) = rail.select(at) {
                            crate::log::error("page", &e);
                        }
                    }
                });
            }
        });
        b.live(rail.clone());
        Ok(rail)
    }

    pub fn title(&self) -> &str {
        self.0.title.text()
    }

    pub fn description(&self) -> &str {
        self.0.description.text()
    }

    /// It comes: from transparent, rising (`02` §8).
    pub fn come(&self) -> Result<()> {
        match self.0.moves.borrow().as_ref() {
            Some(m) => m.page_in(),
            None => Ok(()),
        }
    }

    /// Runs `f` once it has come (now when it is not coming).
    pub fn when_come(&self, f: impl FnOnce() + 'static) {
        match self.0.moves.borrow().as_ref() {
            Some(m) => m.when_still(f),
            None => f(),
        }
    }

    /// It goes: it fades, then `done` runs (`02` §8).
    pub fn go(&self, done: impl FnOnce() + 'static) -> Result<()> {
        match self.0.moves.borrow().as_ref() {
            Some(m) => m.page_out(done),
            None => {
                done();
                Ok(())
            }
        }
    }
}

impl Widget for Frame {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        scene.show_holding(tree, me.node, &me.root, &me.holds)?;
        *me.moves.borrow_mut() = Some(Animated::new(me.cx.motion(), &me.holds.cast()?)?);
        Ok(())
    }

    fn place(&self, _tree: &Tree) -> Result<()> {
        Ok(())
    }
}

/// The sidebar's edge beside the pages: a hairline of `line.subtle` down
/// the window, as macOS sets its sidebar apart (`02` §12's reference).
pub struct Edge(Rc<EdgeInner>);

struct EdgeInner {
    cx: Rc<Context>,
    node: NodeId,
    line: RefCell<Option<SpriteVisual>>,
}

impl Edge {
    /// It takes no room in its row (a node of no width at the sidebar's
    /// edge) and the row's height; its line is one physical pixel wide,
    /// on the sidebar's side.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree) -> Self {
        let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::default());
        Self(Rc::new(EdgeInner {
            cx: Rc::clone(cx),
            node,
            line: RefCell::default(),
        }))
    }
}

impl Widget for Edge {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        let root = cx.ui.compositor().CreateContainerVisual()?;
        let hair = cx
            .ui
            .compositor()
            .CreateColorBrushWithColor(ui_color(cx.colour(LINE_SUBTLE)))?;
        let line = cx.sprite(&root, &hair.cast()?, (0.0, 0.0))?;
        // On the sidebar's side of its edge: the pages are drawn after it.
        let px = 1.0 / cx.scale;
        line.SetOffset(Vector3 {
            X: if cx.rtl() { 0.0 } else { -px },
            Y: 0.0,
            Z: 0.0,
        })?;
        *me.line.borrow_mut() = Some(line);
        scene.show(tree, me.node, &root.cast()?)?;
        self.place(tree)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        if let Some(line) = self.0.line.borrow().as_ref() {
            let r = tree.frame(self.0.node);
            line.SetSize(Vector2 {
                X: 1.0 / self.0.cx.scale,
                Y: r.h,
            })?;
        }
        Ok(())
    }
}
