//! Inside the island's panel (`04` S4): its pages, and round them the
//! page turners, the settings button and the page dots.
//!
//! Every page shown is built, each in a sheet of its own; the one in
//! front shows and takes input, the others are transparent and out of
//! the window's map. Turning goes as `02` §8's pages do: the page that
//! goes fades, the one that comes rises. What a page shows comes from
//! the [`Shared`] it was made with (the island's own, or the Island page's
//! sample), told by [`Pages::changed`].

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Instant;

use vanta_core::island::Page;
use vanta_shell::media;
use vanta_ui::icon::{self, Icon};
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{Align, Insets, Justify, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::motion::Animated;
use vanta_ui::scene::Scene;
use vanta_ui::surface::d2d;
use vanta_ui::text::{Para, Style, TextAlign};
use vanta_ui::tokens::{FILL_STRONG, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::picture::{draw_pixels, Pixels};
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::{Access, Base, Context, Drawing, Range, Role, Widget};
use vanta_ui::window::Window;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ROUNDED_RECT};
use windows::UI::Composition::{ContainerVisual, Visual};

use super::island::{self, Shared};
use super::tokens::island as t;
use crate::i18n::tr;

/// What changed, for the pages that show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    All,
    Media,
    /// A second passed (the track's time).
    Second,
}

/// A page's widgets, and how it hears what changed.
trait Sheet {
    /// Every widget, in the order they are shown.
    fn widgets(&self) -> Vec<Rc<dyn Widget>>;
    fn changed(&self, shared: &Shared, what: Changed) -> Result<()>;
    /// In front of the open panel, or not any more.
    fn front(&self, _shared: &Shared, _on: bool) {}
    /// What takes the keys first when the panel opens with them.
    fn first(&self) -> Option<NodeId> {
        None
    }
}

/// A rectangle, its corners rounded `r`, filled with `colour`.
fn rounded(
    dc: &ID2D1DeviceContext,
    (x, y, w, h): (f32, f32, f32, f32),
    r: f32,
    colour: vanta_ui::tokens::Color,
) -> Result<()> {
    // SAFETY: Direct2D calls on a context in BeginDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
        dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                radiusX: r,
                radiusY: r,
            },
            &brush,
        );
    }
    Ok(())
}

/// A line of `text` in `style`, cut with an ellipsis at `width`.
fn line(
    cx: &Context,
    text: &str,
    style: Style,
    width: f32,
) -> Result<Rc<vanta_ui::text::TextLayout>> {
    cx.text.layout(
        text,
        style,
        Para::new(cx.direction).single_line(),
        width.max(1.0),
    )
}

type Paint = Rc<dyn Fn(&Context, &ID2D1DeviceContext, f32, f32) -> Result<()>>;

/// How a part of a page is drawn from what the pages show.
fn paint(
    shared: &Rc<Shared>,
    f: impl Fn(&Shared, &Context, &ID2D1DeviceContext, (f32, f32)) -> Result<()> + 'static,
) -> Paint {
    let shared = Rc::downgrade(shared);
    Rc::new(move |cx, dc, w, h| match shared.upgrade() {
        Some(shared) => f(&shared, cx, dc, (w, h)),
        None => Ok(()),
    })
}

/// A drawn part of a page, read out by its name; invoked, when it says
/// what that does.
#[derive(Clone)]
struct Painted(Rc<PaintedInner>);

struct PaintedInner {
    base: Base,
    paint: Paint,
    drawing: RefCell<Option<Drawing>>,
    name: RefCell<String>,
}

impl Painted {
    /// `w` DIPs wide (none: as wide as its place), `h` high.
    fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        w: Option<f32>,
        h: f32,
        paint: Paint,
    ) -> Result<Self> {
        let leaf = match w {
            Some(w) => Leaf::Fixed(Size::new(w, h)),
            None => Leaf::Measured(Rc::new(move |space: Size| {
                Size::new(if space.w.is_finite() { space.w } else { 0.0 }, h)
            })),
        };
        let node = tree.add(Kind::Leaf(leaf), Props::default());
        Ok(Self(Rc::new(PaintedInner {
            base: Base::new(cx, node, 0.0)?,
            paint,
            drawing: RefCell::default(),
            name: RefCell::default(),
        })))
    }

    fn name(&self, name: &str) {
        *self.0.name.borrow_mut() = name.to_owned();
    }

    fn repaint(&self) -> Result<()> {
        match self.0.drawing.borrow().as_ref() {
            Some(d) => d.repaint(),
            None => Ok(()),
        }
    }
}

impl Widget for Painted {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        me.base.show(tree, scene)?;
        let cx = Rc::clone(&me.base.cx);
        let paint = Rc::clone(&me.paint);
        let drawing = Drawing::new(
            &me.base.cx,
            &me.base.root,
            me.base.size(),
            Box::new(move |dc, size| paint(&cx, dc, size.Width, size.Height)),
        )?;
        *me.drawing.borrow_mut() = Some(drawing);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.base.place(tree)?;
        if let Some(d) = me.drawing.borrow().as_ref() {
            d.resize(&me.base.cx, me.base.size())?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let name = self.0.name.borrow();
        if !name.is_empty() {
            out.push(Access::new(self.0.base.node, Role::Text, name.clone()));
        }
    }
}

/// A widget as the pages keep it: typed, and as a widget.
fn keep<W: Widget + Clone + 'static>(w: &W, all: &mut Vec<Rc<dyn Widget>>) {
    all.push(Rc::new(w.clone()));
}

/// A row of `gap`, its children in the middle across it.
fn row(tree: &mut Tree, gap: f32) -> NodeId {
    tree.add(
        Kind::Stack(Stack::row().gap(gap).align(Align::Center)),
        Props::default(),
    )
}

/// A column of `gap`, its children as wide as it.
fn column(tree: &mut Tree, gap: f32) -> NodeId {
    tree.add(
        Kind::Stack(Stack::column().gap(gap).align(Align::Stretch)),
        Props::default(),
    )
}

/// A figure `w` wide in a row.
fn figure(cx: &Rc<Context>, tree: &mut Tree, w: f32, end: bool) -> Value {
    let v = Value::new(cx, tree, "", Style::CAPTION, TEXT_SECONDARY);
    let v = if end { v.at_end() } else { v };
    tree.set_props(v.node(), Props::fixed(w, 16.0));
    v
}

use vanta_ui::widgets::label::Value;

use super::overview::percent;

/// A page's own visual and, in it, what fades when it turns.
struct Holder {
    node: NodeId,
    visual: ContainerVisual,
    holds: ContainerVisual,
    moves: RefCell<Option<Animated>>,
}

impl Holder {
    fn new(cx: &Context, tree: &mut Tree, deck: NodeId) -> Result<Self> {
        let node = tree.add(
            Kind::Overlay,
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        tree.append(deck, node);
        let c = cx.ui.compositor();
        Ok(Self {
            node,
            visual: c.CreateContainerVisual()?,
            holds: c.CreateContainerVisual()?,
            moves: RefCell::default(),
        })
    }

    fn show(&self, cx: &Context, tree: &Tree, scene: &mut Scene, front: bool) -> Result<()> {
        self.visual.Children()?.InsertAtTop(&self.holds)?;
        scene.show_holding(tree, self.node, &self.visual, &self.holds)?;
        self.holds.SetOpacity(if front { 1.0 } else { 0.0 })?;
        let moves = Animated::new(cx.ui.motion(), &self.holds.cast::<Visual>()?)?;
        *self.moves.borrow_mut() = Some(moves);
        Ok(())
    }

    fn moves(&self) -> Option<Animated> {
        self.moves.borrow().clone()
    }
}

/// The panel's inside (see the module).
#[derive(Clone)]
pub struct Pages(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    /// The panel's place in the window: all of it is under it.
    area: NodeId,
    shared: Weak<Shared>,
    holders: Vec<Holder>,
    sheets: Vec<Box<dyn Sheet>>,
    /// The turners, the settings button, the page's name and the dots.
    frame: Vec<Rc<dyn Widget>>,
    /// The page's name and the dots, drawn again when it turns.
    marks: Vec<Painted>,
}

/// A page's name, under it in the panel.
pub fn page_name(page: Page) -> &'static str {
    tr(match page {
        Page::NowPlaying => "Now playing",
    })
}

impl Pages {
    /// Builds the pages `shared` shows, in the panel's place in the
    /// window (`shared.area`).
    pub fn build(b: &mut Builder, shared: &Rc<Shared>) -> Result<Self> {
        let cx = Rc::clone(b.cx());
        let page = b.page();
        Self::make(&cx, b.tree(), page, shared)
    }

    /// The same in `page`, a node of `tree` (the Island page's stage has a
    /// tree of its own).
    pub fn make(
        cx: &Rc<Context>,
        tree: &mut Tree,
        page: NodeId,
        shared: &Rc<Shared>,
    ) -> Result<Self> {
        let cx = Rc::clone(cx);
        let fill = || Props::aligned(Align::Stretch, Align::Stretch);
        let area = tree.add(Kind::Padding(shared.area.get()), fill());
        tree.append(page, area);
        let panel = tree.add(Kind::Overlay, fill());
        tree.append(area, panel);
        let inner = tree.add(
            Kind::Padding(Insets {
                start: t::PAD_SIDE,
                top: t::PAD_TOP,
                end: t::PAD_SIDE,
                bottom: t::PAD_BOTTOM,
            }),
            fill(),
        );
        tree.append(panel, inner);
        let deck = tree.add(Kind::Overlay, fill());
        tree.append(inner, deck);
        let shown = shared.pages.borrow().clone();
        let mut holders = Vec::new();
        let mut sheets: Vec<Box<dyn Sheet>> = Vec::new();
        for p in &shown {
            let holder = Holder::new(&cx, tree, deck)?;
            let at = holder.node;
            holders.push(holder);
            let sheet: Box<dyn Sheet> = match p {
                Page::NowPlaying => Box::new(NowPlaying::new(&cx, tree, at, shared)?),
            };
            sheets.push(sheet);
        }
        let mut frame: Vec<Rc<dyn Widget>> = Vec::new();
        let mut marks = Vec::new();
        // The page's name, between the settings button and the panel's
        // other side.
        let name = Painted::new(
            &cx,
            tree,
            Some(t::WIDTH - 2.0 * (t::EDGE + 32.0 + 8.0)),
            16.0,
            paint(shared, |shared, cx, dc, (w, _)| {
                let page = shared.pages.borrow().get(shared.current.get()).copied();
                let Some(page) = page else {
                    return Ok(());
                };
                let centred = Para::new(cx.direction)
                    .single_line()
                    .align(TextAlign::Center);
                let text = cx
                    .text
                    .layout(page_name(page), Style::CAPTION, centred, w)?;
                text.draw(dc, 0.0, 0.0, cx.colour(TEXT_SECONDARY))
            }),
        )?;
        let at = tree.add(
            Kind::Padding(Insets {
                bottom: t::NAME_FROM_FOOT - 8.0,
                ..Insets::all(0.0)
            }),
            Props::aligned(Align::Center, Align::End),
        );
        tree.append(at, name.node());
        tree.append(panel, at);
        keep(&name, &mut frame);
        marks.push(name);
        if shown.len() > 1 {
            let lift = t::PAD_BOTTOM - t::PAD_TOP;
            for (icon, name, by, align) in [
                (Icon::ChevronLeft, tr("Previous page"), -1, Align::Start),
                (Icon::ChevronRight, tr("Next page"), 1, Align::End),
            ] {
                let at = tree.add(
                    Kind::Padding(Insets {
                        start: t::EDGE,
                        top: 0.0,
                        end: t::EDGE,
                        bottom: lift,
                    }),
                    Props::aligned(align, Align::Center),
                );
                let button = IconButton::new(&cx, tree, icon, name, Variant::Ghost)?;
                button.on_invoke(move || island::turn(by));
                tree.append(at, button.node());
                tree.append(panel, at);
                keep(&button, &mut frame);
            }
            let n = shown.len() as f32;
            let w = (n - 1.0) * (t::DOT + t::DOT_GAP) + t::DOT_CURRENT;
            let painted = Painted::new(
                &cx,
                tree,
                Some(w),
                t::DOT,
                paint(shared, |shared, cx, dc, (w, _)| {
                    let n = shared.pages.borrow().len();
                    let current = shared.current.get();
                    let rtl = cx.direction == vanta_ui::layout::Direction::Rtl;
                    let mut x = 0.0;
                    for i in 0..n {
                        let (long, colour) = if i == current {
                            (t::DOT_CURRENT, cx.colour(TEXT_PRIMARY))
                        } else {
                            (t::DOT, cx.seen(cx.colour(TEXT_TERTIARY)))
                        };
                        let at = if rtl { w - x - long } else { x };
                        rounded(dc, (at, 0.0, long, t::DOT), t::DOT / 2.0, colour)?;
                        x += long + t::DOT_GAP;
                    }
                    Ok(())
                }),
            )?;
            let at = tree.add(
                Kind::Padding(Insets {
                    bottom: t::DOTS_FROM_FOOT - t::DOT / 2.0,
                    ..Insets::all(0.0)
                }),
                Props::aligned(Align::Center, Align::End),
            );
            tree.append(at, painted.node());
            tree.append(panel, at);
            keep(&painted, &mut frame);
            marks.push(painted);
        }
        let at = tree.add(
            Kind::Padding(Insets {
                start: t::EDGE,
                bottom: t::NAME_FROM_FOOT - 16.0,
                ..Insets::all(0.0)
            }),
            Props::aligned(Align::Start, Align::End),
        );
        let settings = IconButton::new(
            &cx,
            tree,
            Icon::Settings,
            tr("Island settings"),
            Variant::Ghost,
        )?;
        settings.on_invoke(|| {
            if let Err(e) = island::settings() {
                crate::log::error("island", &e);
            }
        });
        tree.append(at, settings.node());
        tree.append(panel, at);
        keep(&settings, &mut frame);
        Ok(Self(Rc::new(Inner {
            cx,
            area,
            shared: Rc::downgrade(shared),
            holders,
            sheets,
            frame,
            marks,
        })))
    }

    fn current(&self) -> usize {
        self.0
            .shared
            .upgrade()
            .map_or(0, |s| s.current.get())
            .min(self.0.sheets.len().saturating_sub(1))
    }

    /// Tells the pages what changed.
    pub fn changed(&self, what: Changed) -> Result<()> {
        let Some(shared) = self.0.shared.upgrade() else {
            return Ok(());
        };
        for sheet in &self.0.sheets {
            sheet.changed(&shared, what)?;
        }
        if what == Changed::All {
            for m in &self.0.marks {
                m.repaint()?;
            }
        }
        Ok(())
    }

    /// The panel opened on the page in front.
    pub fn opened(&self) -> Result<()> {
        let Some(shared) = self.0.shared.upgrade() else {
            return Ok(());
        };
        let current = self.current();
        for (i, h) in self.0.holders.iter().enumerate() {
            h.holds.SetOpacity(if i == current { 1.0 } else { 0.0 })?;
        }
        for (i, sheet) in self.0.sheets.iter().enumerate() {
            sheet.front(&shared, i == current);
        }
        self.0.cx.remap();
        for m in &self.0.marks {
            m.repaint()?;
        }
        Ok(())
    }

    /// The panel closes: nothing is in front.
    pub fn closing(&self) {
        if let Some(shared) = self.0.shared.upgrade() {
            for sheet in &self.0.sheets {
                sheet.front(&shared, false);
            }
        }
    }

    /// Turns from page `from` to page `to`.
    pub fn switch(&self, from: usize, to: usize) -> Result<()> {
        let me = &self.0;
        if let Some(m) = me.holders.get(from).and_then(Holder::moves) {
            m.page_out(|| {})?;
        }
        if let Some(m) = me.holders.get(to).and_then(Holder::moves) {
            m.page_in()?;
        }
        if let Some(shared) = me.shared.upgrade() {
            if let Some(s) = me.sheets.get(from) {
                s.front(&shared, false);
            }
            if let Some(s) = me.sheets.get(to) {
                s.front(&shared, true);
            }
        }
        for m in &me.marks {
            m.repaint()?;
        }
        me.cx.remap();
        Ok(())
    }

    /// What takes the keys first in the page in front.
    pub fn first(&self) -> Option<NodeId> {
        self.0.sheets.get(self.current()).and_then(|s| s.first())
    }

    fn live(&self) -> Vec<Rc<dyn Widget>> {
        let mut out = self.0.frame.clone();
        if let Some(s) = self.0.sheets.get(self.current()) {
            out.extend(s.widgets());
        }
        out
    }
}

impl Widget for Pages {
    fn node(&self) -> NodeId {
        self.0.area
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let current = self.current();
        for (i, h) in me.holders.iter().enumerate() {
            h.show(&me.cx, tree, scene, i == current)?;
        }
        for sheet in &me.sheets {
            for w in sheet.widgets() {
                w.show(tree, scene)?;
            }
        }
        for w in &me.frame {
            w.show(tree, scene)?;
        }
        if let Some(shared) = me.shared.upgrade() {
            for sheet in &me.sheets {
                sheet.changed(&shared, Changed::All)?;
            }
        }
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        for sheet in &self.0.sheets {
            for w in sheet.widgets() {
                w.place(tree)?;
            }
        }
        for w in &self.0.frame {
            w.place(tree)?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        for w in self.live() {
            w.interactive(map);
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        for w in self.live() {
            if w.input(window, event)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        for w in self.live() {
            w.access(out);
        }
    }
}

/// The time as a track's clock shows it ("3:07", "1:02:03").
fn clock(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Now playing: the cover, the title, the artist and the player, the
/// scrubber, the controls, and bars that bounce while it plays.
#[derive(Clone)]
struct NowPlaying(Rc<PlayingInner>);

struct PlayingInner {
    cx: Rc<Context>,
    art: Painted,
    head: Painted,
    bars: Bars,
    position: Value,
    scrubber: Slider,
    length: Value,
    previous: Button,
    toggle: Button,
    next: Button,
    front: Cell<bool>,
}

impl NowPlaying {
    fn new(cx: &Rc<Context>, tree: &mut Tree, at: NodeId, shared: &Rc<Shared>) -> Result<Self> {
        let col = column(tree, vanta_ui::tokens::space::SCALE[2]);
        tree.append(at, col);
        let top = row(tree, vanta_ui::tokens::space::SCALE[3]);
        tree.append(col, top);
        let art = Painted::new(
            cx,
            tree,
            Some(t::ART),
            t::ART,
            paint(shared, |shared, cx, dc, (w, h)| {
                let track = shared.track.borrow();
                match track.as_ref().and_then(media::artwork) {
                    Some(a) => {
                        let pixels = Pixels {
                            width: a.width,
                            height: a.height,
                            bgra: a.bgra.clone(),
                        };
                        draw_pixels(dc, &pixels, (0.0, 0.0, w, h))
                    }
                    None => {
                        rounded(dc, (0.0, 0.0, w, h), t::ART_RADIUS, cx.colour(FILL_STRONG))?;
                        let s = w / 2.0;
                        icon::draw(
                            dc,
                            Icon::Disc3,
                            ((w - s) / 2.0, (h - s) / 2.0),
                            s,
                            cx.seen(cx.colour(TEXT_TERTIARY)),
                            cx.direction,
                        )
                    }
                }
            }),
        )?;
        art.0.base.set_radius(t::ART_RADIUS)?;
        tree.append(top, art.node());
        let text_w = t::INNER - t::ART - 12.0 - Bars::WIDTH - 8.0;
        let head = Painted::new(
            cx,
            tree,
            Some(text_w),
            t::ART,
            paint(shared, |shared, cx, dc, (w, _)| {
                let track = shared.track.borrow();
                let rtl = cx.direction == vanta_ui::layout::Direction::Rtl;
                let Some(track) = track.as_ref() else {
                    let none = line(cx, tr("Nothing is playing"), Style::BODY, w)?;
                    return none.draw(
                        dc,
                        0.0,
                        (t::ART - none.size().h) / 2.0,
                        cx.colour(TEXT_SECONDARY),
                    );
                };
                let title = line(cx, &track.title, Style::BODY_STRONG, w)?;
                title.draw(dc, 0.0, 0.0, cx.colour(TEXT_PRIMARY))?;
                let artist = line(cx, &track.artist, Style::CAPTION, w)?;
                artist.draw(dc, 0.0, 20.0, cx.colour(TEXT_SECONDARY))?;
                let player = track.players.iter().find(|p| p.id == track.player);
                if let Some(p) = player {
                    let s = 14.0;
                    let x_icon = if rtl { w - s } else { 0.0 };
                    let y = 36.0;
                    let mut x_text = s + 6.0;
                    match p.icon.as_ref() {
                        Some(i) => {
                            let pixels = Pixels {
                                width: i.width,
                                height: i.height,
                                bgra: i.bgra.clone(),
                            };
                            draw_pixels(dc, &pixels, (x_icon, y + 1.0, s, s))?;
                        }
                        None => x_text = 0.0,
                    }
                    let name = line(cx, &p.name, Style::CAPTION, w - x_text)?;
                    name.draw(
                        dc,
                        if rtl { 0.0 } else { x_text },
                        y,
                        cx.colour(TEXT_SECONDARY),
                    )?;
                }
                Ok(())
            }),
        )?;
        tree.append(top, head.node());
        // A sample's stand still: nothing plays.
        let bars = Bars::new(cx, tree, !shared.sample)?;
        tree.append(top, bars.0.base.node);
        // Media controls and their position run left to right in both
        // directions (as their icons do): right to left, the row is put
        // in backwards for the layout to turn it round.
        let rtl = cx.rtl();
        let scrub = row(tree, vanta_ui::tokens::space::SCALE[2]);
        tree.append(col, scrub);
        let position = figure(cx, tree, t::TIME, rtl);
        let scrubber = Slider::new(
            cx,
            tree,
            tr("Position in the track"),
            Range {
                min: 0.0,
                max: 1000.0,
                value: 0.0,
                step: 10.0,
            },
        )?
        .width(tree, t::INNER - 2.0 * t::TIME - 16.0)
        .left_to_right()
        .format(|v| percent(v / 10.0));
        scrubber.on_settle(|v| island::media_seek(v / 1000.0));
        let length = figure(cx, tree, t::TIME, !rtl);
        let mut parts = [position.node(), scrubber.node(), length.node()];
        if rtl {
            parts.reverse();
        }
        for n in parts {
            tree.append(scrub, n);
        }
        let controls = tree.add(
            Kind::Stack(
                Stack::row()
                    .gap(vanta_ui::tokens::space::SCALE[4])
                    .align(Align::Center)
                    .justify(Justify::Center),
            ),
            Props::default(),
        );
        tree.append(col, controls);
        let previous = IconButton::new(
            cx,
            tree,
            Icon::SkipBack,
            tr("Previous track"),
            Variant::Ghost,
        )?;
        previous.on_invoke(|| island::media_control(media::Control::Previous));
        let toggle = IconButton::new(cx, tree, Icon::Play, tr("Play"), Variant::Secondary)?;
        toggle.on_invoke(|| island::media_control(media::Control::PlayPause));
        let next = IconButton::new(
            cx,
            tree,
            Icon::SkipForward,
            tr("Next track"),
            Variant::Ghost,
        )?;
        next.on_invoke(|| island::media_control(media::Control::Next));
        let mut buttons = [previous.node(), toggle.node(), next.node()];
        if rtl {
            buttons.reverse();
        }
        for n in buttons {
            tree.append(controls, n);
        }
        Ok(Self(Rc::new(PlayingInner {
            cx: Rc::clone(cx),
            art,
            head,
            bars,
            position,
            scrubber,
            length,
            previous,
            toggle,
            next,
            front: Cell::new(false),
        })))
    }

    fn times(&self, track: Option<&media::Track>) -> Result<()> {
        let me = &self.0;
        let line = track.and_then(|t| t.timeline);
        match line {
            Some(l) if l.duration.as_secs() > 0 => {
                let at = l.position_at(Instant::now());
                me.position.set_text(&clock(at))?;
                me.length.set_text(&clock(l.duration))?;
                if !me.scrubber.dragged() {
                    let f = at.as_secs_f64() / l.duration.as_secs_f64();
                    me.scrubber.set_value((f * 1000.0).clamp(0.0, 1000.0))?;
                }
                me.scrubber.set_enabled(l.seekable())?;
            }
            _ => {
                me.position.set_text("")?;
                me.length.set_text("")?;
                me.scrubber.set_value(0.0)?;
                me.scrubber.set_enabled(false)?;
            }
        }
        Ok(())
    }
}

impl Sheet for NowPlaying {
    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all = Vec::new();
        keep(&me.art, &mut all);
        keep(&me.head, &mut all);
        keep(&me.bars, &mut all);
        keep(&me.position, &mut all);
        keep(&me.scrubber, &mut all);
        keep(&me.length, &mut all);
        keep(&me.previous, &mut all);
        keep(&me.toggle, &mut all);
        keep(&me.next, &mut all);
        all
    }

    fn changed(&self, shared: &Shared, what: Changed) -> Result<()> {
        let me = &self.0;
        let track = shared.track.borrow().clone();
        self.times(track.as_ref())?;
        if what == Changed::Second {
            return Ok(());
        }
        me.art.repaint()?;
        me.head.repaint()?;
        let name = match &track {
            Some(t) => format!("{}, {}", t.title, t.artist),
            None => tr("Nothing is playing").to_owned(),
        };
        me.head.name(&name);
        let playing = track.as_ref().is_some_and(|t| t.playing);
        me.toggle
            .set_icon(if playing { Icon::Pause } else { Icon::Play })?;
        me.toggle
            .set_label(if playing { tr("Pause") } else { tr("Play") })?;
        me.toggle
            .set_enabled(track.as_ref().is_some_and(|t| t.toggle))?;
        me.previous
            .set_enabled(track.as_ref().is_some_and(|t| t.previous))?;
        me.next
            .set_enabled(track.as_ref().is_some_and(|t| t.next))?;
        me.bars.set(playing && me.front.get())?;
        let _ = &me.cx;
        Ok(())
    }

    fn front(&self, shared: &Shared, on: bool) {
        let me = &self.0;
        me.front.set(on);
        let playing = shared.track.borrow().as_ref().is_some_and(|t| t.playing);
        if let Err(e) = me.bars.set(on && playing) {
            crate::log::error("island", &e);
        }
    }

    fn first(&self) -> Option<NodeId> {
        Some(self.0.toggle.node())
    }
}

/// The bars that bounce while a track plays: composition keyframes, no
/// timer; still, low, when it does not.
#[derive(Clone)]
struct Bars(Rc<BarsInner>);

struct BarsInner {
    base: Base,
    bars: RefCell<Vec<windows::UI::Composition::SpriteVisual>>,
    on: Cell<bool>,
    bounce: bool,
}

impl Bars {
    const WIDTH: f32 = t::BARS as f32 * t::BAR + (t::BARS as f32 - 1.0) * t::BAR_GAP;

    fn new(cx: &Rc<Context>, tree: &mut Tree, bounce: bool) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(Self::WIDTH, t::BARS_HIGH))),
            Props::default(),
        );
        Ok(Self(Rc::new(BarsInner {
            base: Base::new(cx, node, 0.0)?,
            bars: RefCell::default(),
            on: Cell::new(false),
            bounce,
        })))
    }

    /// Bouncing, or still.
    fn set(&self, on: bool) -> Result<()> {
        let me = &self.0;
        if me.on.replace(on) == on {
            return Ok(());
        }
        let cx = &me.base.cx;
        let motion = cx.ui.motion();
        let still = !me.bounce || motion.reduced();
        for (i, bar) in me.bars.borrow().iter().enumerate() {
            bar.StopAnimation(&windows::core::HSTRING::from("Scale.Y"))?;
            if on && !still {
                // Each its own bounce, as the reference's.
                let a = motion.keyframes(
                    t::BOUNCE * (1.0 + 0.17 * i as f32),
                    &[(0.0, 0.35), (0.3, 1.0), (0.6, 0.5), (1.0, 0.35)],
                )?;
                a.SetIterationBehavior(
                    windows::UI::Composition::AnimationIterationBehavior::Forever,
                )?;
                bar.StartAnimation(&windows::core::HSTRING::from("Scale.Y"), &a)?;
            } else {
                bar.SetScale(windows_numerics::Vector3 {
                    X: 1.0,
                    Y: 0.7,
                    Z: 1.0,
                })?;
            }
        }
        // Nothing plays: no bars.
        me.base.root.SetOpacity(if on { 1.0 } else { 0.0 })?;
        Ok(())
    }
}

impl Widget for Bars {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        me.base.show(tree, scene)?;
        let cx = &me.base.cx;
        let c = cx.ui.compositor();
        let rtl = cx.direction == vanta_ui::layout::Direction::Rtl;
        let mut bars = Vec::new();
        for i in 0..t::BARS {
            let bar = c.CreateSpriteVisual()?;
            bar.SetBrush(&c.CreateColorBrushWithColor(vanta_ui::surface::ui_color(cx.accent))?)?;
            let x = i as f32 * (t::BAR + t::BAR_GAP);
            let x = if rtl { Self::WIDTH - x - t::BAR } else { x };
            bar.SetOffset(windows_numerics::Vector3 {
                X: x,
                Y: 0.0,
                Z: 0.0,
            })?;
            bar.SetSize(windows_numerics::Vector2 {
                X: t::BAR,
                Y: t::BARS_HIGH,
            })?;
            // They grow from their foot.
            bar.SetCenterPoint(windows_numerics::Vector3 {
                X: 0.0,
                Y: t::BARS_HIGH,
                Z: 0.0,
            })?;
            bar.SetScale(windows_numerics::Vector3 {
                X: 1.0,
                Y: 0.35,
                Z: 1.0,
            })?;
            me.base.root.Children()?.InsertAtTop(&bar)?;
            bars.push(bar);
        }
        *me.bars.borrow_mut() = bars;
        me.base.root.SetOpacity(0.0)?;
        let on = me.on.replace(false);
        self.set(on)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.base.place(tree).map(|_| ())
    }
}
