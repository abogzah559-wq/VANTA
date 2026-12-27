//! Inside the island's panel (`04` S4): its pages, and round them the
//! page turners, the settings button and the page dots.
//!
//! Every page shown is built, each in a sheet of its own; the one in
//! front shows and takes input, the others are transparent and out of
//! the window's map. Turning goes as `02` §8's pages do: the page that
//! goes fades, the one that comes rises. What a page shows comes from
//! the [`Shared`] it was made with (the island's own, or the Island page's
//! sample), told by [`Pages::changed`]; a page whose rows came or went
//! (the mixer's apps, the to-dos, the accessories, the sound devices) is
//! built again with the rest ([`super::island::rebuild`]).

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Instant;

use vanta_core::island::{Page, Phase};
use vanta_core::overlay::Metric;
use vanta_shell::{accessories, audio, media};
use vanta_ui::icon::{self, Icon};
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{Align, Insets, Justify, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::motion::Animated;
use vanta_ui::scene::Scene;
use vanta_ui::surface::d2d;
use vanta_ui::text::{Para, Style, TextAlign};
use vanta_ui::tokens::{status, FILL_STRONG, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY};
use vanta_ui::tokens::{DANGER, OK};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::chart::{BarMeter, Sparkline};
use vanta_ui::widgets::choice::{Checkbox, Toggle};
use vanta_ui::widgets::field::TextField;
use vanta_ui::widgets::layer::Layer;
use vanta_ui::widgets::picture::{draw_pixels, Pixels};
use vanta_ui::widgets::progress::ProgressRing;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Access, Base, Checked, Context, Drawing, Range, Role, Widget};
use vanta_ui::window::Window;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ROUNDED_RECT};
use windows::UI::Composition::{ContainerVisual, Visual};

use super::island::{self, Shared};
use super::overlay_face::{self as face, Readings, Tone};
use super::tokens::island as t;
use crate::i18n::{tr, trf};

/// What changed, for the pages that show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    All,
    Media,
    Sound,
    Apps,
    Accessories,
    Readings,
    /// A second passed (the track's time, the focus timer's).
    Second,
    Timer,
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
    /// The part of it the wheel scrolls.
    fn scrolls(&self) -> Option<NodeId> {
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

/// A figure and its unit as Windows writes them (Task Manager): "6%",
/// "45°C", "12 W".
fn with_unit(number: &str, unit: &str) -> String {
    match unit {
        "" => number.to_owned(),
        "%" => percent(number.parse().unwrap_or(0.0)),
        "°C" => format!("{number}{unit}"),
        _ => format!("{number} {unit}"),
    }
}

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
        Page::Volume => "Sound",
        Page::Mixer => "App mixer",
        Page::Todo => "To-do",
        Page::Focus => "Focus timer",
        Page::Devices => "Devices",
        Page::Actions => "Quick actions",
        Page::System => "System",
    })
}

impl Pages {
    /// Builds the pages `shared` shows, in the panel's place in the
    /// window (`shared.area`).
    pub fn build(b: &mut Builder, shared: &Rc<Shared>) -> Result<Self> {
        let cx = Rc::clone(b.cx());
        let layer = b.layer().clone();
        let page = b.page();
        Self::make(&cx, &layer, b.tree(), page, shared)
    }

    /// The same in `page`, a node of `tree` (the Island page's stage has a
    /// tree of its own).
    pub fn make(
        cx: &Rc<Context>,
        layer: &Layer,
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
                Page::Volume => Box::new(Volume::new(&cx, layer, tree, at, shared)?),
                Page::Mixer => Box::new(Mixer::new(&cx, tree, at, shared)?),
                Page::Todo => Box::new(Todo::new(&cx, tree, at, shared)?),
                Page::Focus => Box::new(Focus::new(&cx, tree, at, shared)?),
                Page::Devices => Box::new(Devices::new(&cx, tree, at, shared)?),
                Page::Actions => Box::new(Actions::new(&cx, tree, at, shared)?),
                Page::System => Box::new(System::new(&cx, tree, at, shared)?),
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

    /// The part of the page in front the wheel scrolls.
    pub fn scrolls(&self) -> Option<NodeId> {
        self.0.sheets.get(self.current()).and_then(|s| s.scrolls())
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
        if !matches!(what, Changed::All | Changed::Media | Changed::Second) {
            return Ok(());
        }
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

/// Volume and devices: the speakers' volume and mute, the output, the
/// microphone's mute and level, the input.
#[derive(Clone)]
struct Volume(Rc<VolumeInner>);

struct VolumeInner {
    ui: Rc<vanta_ui::Ui>,
    speaker: Button,
    volume: Slider,
    percent: Value,
    output: Select,
    mic: Button,
    level: BarMeter,
    input: Select,
    /// The devices the selects list, as built.
    lists: (Vec<String>, Vec<String>),
    front: Cell<bool>,
    /// The meter's reading's count (a later one ends an earlier loop).
    reading: Cell<u64>,
}

/// A select of `devices`, the default chosen; their ids.
fn devices_select(
    cx: &Rc<Context>,
    layer: &Layer,
    tree: &mut Tree,
    name: &str,
    devices: &[audio::Device],
    none: &str,
) -> Result<(Select, Vec<String>)> {
    let names: Vec<String> = devices.iter().map(|d| d.name.clone()).collect();
    let chosen = devices.iter().position(|d| d.is_default);
    let select = Select::new(cx, layer, tree, name, &names, chosen)?;
    if devices.is_empty() {
        select.set_placeholder(none)?;
        select.set_enabled(false)?;
    }
    tree.set_props(select.node(), Props::fixed(t::INNER, 32.0));
    let ids: Vec<String> = devices.iter().map(|d| d.id.clone()).collect();
    let picked = ids.clone();
    select.on_change(move |i| {
        if let Some(id) = picked.get(i) {
            if let Err(e) = audio::set_default(id) {
                crate::log::info(&format!("island: setting the default device: {e}"));
            }
        }
    });
    Ok((select, ids))
}

impl Volume {
    fn new(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        at: NodeId,
        shared: &Shared,
    ) -> Result<Self> {
        let sound = shared.sound.borrow().clone();
        let col = column(tree, vanta_ui::tokens::space::SCALE[1]);
        tree.append(at, col);
        let out = row(tree, vanta_ui::tokens::space::SCALE[2]);
        tree.append(col, out);
        let speaker = IconButton::new(
            cx,
            tree,
            Icon::Volume2,
            tr("Mute the sound"),
            Variant::Ghost,
        )?;
        speaker.on_invoke(|| {
            let muted = island::shared().sound.borrow().output.muted;
            if let Err(e) = audio::set_mute(audio::Flow::Output, Some(!muted)) {
                crate::log::info(&format!("island: muting the sound: {e}"));
            }
        });
        let volume = Slider::new(
            cx,
            tree,
            tr("Volume"),
            Range {
                min: 0.0,
                max: 100.0,
                value: f64::from(sound.output.volume),
                step: 1.0,
            },
        )?
        .width(tree, t::INNER - 32.0 - t::FIGURE - 16.0)
        .format(percent);
        volume.on_change(|v| {
            if let Err(e) = audio::set_volume(audio::Flow::Output, v.round() as u32) {
                crate::log::info(&format!("island: setting the volume: {e}"));
            }
        });
        let percent = figure(cx, tree, t::FIGURE, true);
        tree.append(out, speaker.node());
        tree.append(out, volume.node());
        tree.append(out, percent.node());
        let (output, outputs) = devices_select(
            cx,
            layer,
            tree,
            tr("Output device"),
            &sound.output.devices,
            tr("No output device"),
        )?;
        tree.append(col, output.node());
        // The output's rows and the input's apart by the column's gap
        // twice: the four rows fill the page's height.
        let gap = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::default());
        tree.append(col, gap);
        let inp = row(tree, vanta_ui::tokens::space::SCALE[2]);
        tree.append(col, inp);
        let mic = IconButton::new(
            cx,
            tree,
            Icon::Mic,
            tr("Mute the microphone"),
            Variant::Ghost,
        )?;
        mic.on_invoke(|| {
            let muted = island::shared().sound.borrow().input.muted;
            if let Err(e) = audio::set_mute(audio::Flow::Input, Some(!muted)) {
                crate::log::info(&format!("island: muting the microphone: {e}"));
            }
        });
        let level = BarMeter::new(cx, tree, tr("Microphone level"), 0.0)?;
        // From the volume's track's start to its end (the slider's width,
        // less the thumb's half at each end).
        let track_end = t::INNER - t::FIGURE - 16.0;
        tree.set_props(
            level.node(),
            Props::fixed(track_end - t::TRACK_START, vanta_ui::tokens::chart::METER),
        );
        let inset = tree.add(
            Kind::Padding(Insets {
                start: vanta_ui::tokens::widget::THUMB / 2.0,
                ..Insets::all(0.0)
            }),
            Props::default(),
        );
        tree.append(inset, level.node());
        tree.append(inp, mic.node());
        tree.append(inp, inset);
        let (input, inputs) = devices_select(
            cx,
            layer,
            tree,
            tr("Input device"),
            &sound.input.devices,
            tr("No microphone"),
        )?;
        tree.append(col, input.node());
        Ok(Self(Rc::new(VolumeInner {
            ui: Rc::clone(&cx.ui),
            speaker,
            volume,
            percent,
            output,
            mic,
            level,
            input,
            lists: (outputs, inputs),
            front: Cell::new(false),
            reading: Cell::new(0),
        })))
    }

    /// Reads the microphone's level while the page is in front.
    fn meter(&self, shared: &Shared) {
        let me = &self.0;
        if shared.sample {
            let _ = me.level.set_value(t::SAMPLE_LEVEL);
            return;
        }
        let count = me.reading.get() + 1;
        me.reading.set(count);
        if !me.front.get() {
            let _ = me.level.set_value(0.0);
            return;
        }
        let Some(meter) = audio::Meter::input() else {
            return;
        };
        let weak = Rc::downgrade(&self.0);
        let meter = Rc::new(meter);
        fn tick(weak: Weak<VolumeInner>, meter: Rc<audio::Meter>, count: u64) {
            let Some(me) = weak.upgrade() else {
                return;
            };
            if me.reading.get() != count || !me.front.get() {
                return;
            }
            let muted = island::shared().sound.borrow().input.muted;
            let v = if muted { 0.0 } else { f64::from(meter.peak()) };
            if let Err(e) = me.level.set_value(v) {
                crate::log::error("island", &e);
            }
            let ui = Rc::clone(&me.ui);
            let _ = ui.after(t::METER_EVERY, move || tick(weak, meter, count));
        }
        tick(weak, meter, count);
    }
}

impl Sheet for Volume {
    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all = Vec::new();
        keep(&me.speaker, &mut all);
        keep(&me.volume, &mut all);
        keep(&me.percent, &mut all);
        keep(&me.output, &mut all);
        keep(&me.mic, &mut all);
        keep(&me.level, &mut all);
        keep(&me.input, &mut all);
        all
    }

    fn changed(&self, shared: &Shared, what: Changed) -> Result<()> {
        if !matches!(what, Changed::All | Changed::Sound) {
            return Ok(());
        }
        let me = &self.0;
        let s = shared.sound.borrow().clone();
        let ids = |e: &audio::Endpoint| e.devices.iter().map(|d| d.id.clone()).collect::<Vec<_>>();
        if ids(&s.output) != me.lists.0 || ids(&s.input) != me.lists.1 {
            island::rebuild();
            return Ok(());
        }
        let out = &s.output;
        me.volume.set_enabled(out.available)?;
        me.speaker.set_enabled(out.available)?;
        if !me.volume.dragged() {
            me.volume.set_value(f64::from(out.volume))?;
        }
        me.percent.set_text(&if out.available {
            percent(f64::from(out.volume))
        } else {
            String::new()
        })?;
        let speaker = if out.muted || out.volume == 0 {
            Icon::VolumeX
        } else if out.volume < 34 {
            Icon::Volume
        } else if out.volume < 67 {
            Icon::Volume1
        } else {
            Icon::Volume2
        };
        me.speaker.set_icon(speaker)?;
        me.speaker.set_label(if out.muted {
            tr("Unmute the sound")
        } else {
            tr("Mute the sound")
        })?;
        let inp = &s.input;
        me.mic.set_enabled(inp.available)?;
        me.mic
            .set_icon(if inp.muted { Icon::MicOff } else { Icon::Mic })?;
        me.mic.set_label(if inp.muted {
            tr("Unmute the microphone")
        } else {
            tr("Mute the microphone")
        })?;
        me.level.set_tone(if inp.muted {
            vanta_ui::widgets::status::Tone::Danger
        } else {
            vanta_ui::widgets::status::Tone::Info
        })?;
        if let Some(i) = out.devices.iter().position(|d| d.is_default) {
            me.output.set_chosen(Some(i))?;
        }
        if let Some(i) = inp.devices.iter().position(|d| d.is_default) {
            me.input.set_chosen(Some(i))?;
        }
        Ok(())
    }

    fn front(&self, shared: &Shared, on: bool) {
        if self.0.front.replace(on) != on {
            self.meter(shared);
        }
    }

    fn first(&self) -> Option<NodeId> {
        Some(self.0.volume.node())
    }
}

/// The app mixer: each app's volume and mute, Windows' system sounds
/// first.
#[derive(Clone)]
struct Mixer(Rc<MixerInner>);

struct MixerInner {
    scroll: ScrollView,
    names: Vec<Painted>,
    rows: Vec<(u32, Button, Slider, Value)>,
    empty: Option<Value>,
}

impl Mixer {
    fn new(cx: &Rc<Context>, tree: &mut Tree, at: NodeId, shared: &Shared) -> Result<Self> {
        let apps = shared.apps.borrow().clone();
        let col = column(tree, vanta_ui::tokens::space::SCALE[1]);
        let mut names = Vec::new();
        let mut rows = Vec::new();
        let mut empty = None;
        if apps.is_empty() {
            let v = Value::new(
                cx,
                tree,
                tr("No app is playing sound"),
                Style::BODY,
                TEXT_SECONDARY,
            );
            tree.append(col, v.node());
            empty = Some(v);
        }
        for app in &apps {
            let label = if app.is_system {
                tr("System sounds").to_owned()
            } else {
                app.name.clone()
            };
            let name = Painted::new(
                cx,
                tree,
                None,
                16.0,
                Rc::new({
                    let label = label.clone();
                    move |cx, dc, w, _| {
                        let rtl = cx.direction == vanta_ui::layout::Direction::Rtl;
                        let text = line(cx, &label, Style::CAPTION, w - t::TRACK_START)?;
                        text.draw(
                            dc,
                            if rtl { 0.0 } else { t::TRACK_START },
                            0.0,
                            cx.colour(TEXT_SECONDARY),
                        )
                    }
                }),
            )?;
            name.name(&label);
            tree.append(col, name.node());
            let r = row(tree, vanta_ui::tokens::space::SCALE[2]);
            tree.append(col, r);
            let pid = app.pid;
            let mute = IconButton::new(
                cx,
                tree,
                Icon::Volume2,
                &trf("Mute {}", &[&label]),
                Variant::Ghost,
            )?;
            mute.on_invoke(move || {
                let muted = island::shared()
                    .apps
                    .borrow()
                    .iter()
                    .find(|a| a.pid == pid)
                    .is_some_and(|a| a.muted);
                if let Err(e) = audio::set_app_mute(pid, !muted) {
                    crate::log::info(&format!("island: muting an app: {e}"));
                }
            });
            let slider = Slider::new(
                cx,
                tree,
                &trf("{} volume", &[&label]),
                Range {
                    min: 0.0,
                    max: 100.0,
                    value: f64::from(app.volume),
                    step: 1.0,
                },
            )?
            .width(tree, t::INNER - 32.0 - t::FIGURE - 16.0 - 8.0)
            .format(percent);
            slider.on_change(move |v| {
                if let Err(e) = audio::set_app_volume(pid, v.round() as u32) {
                    crate::log::info(&format!("island: setting an app's volume: {e}"));
                }
            });
            let percent = figure(cx, tree, t::FIGURE, true);
            tree.append(r, mute.node());
            tree.append(r, slider.node());
            tree.append(r, percent.node());
            names.push(name);
            rows.push((pid, mute, slider, percent));
        }
        let scroll = ScrollView::new(cx, tree, col, tr("Apps"))?;
        tree.set_props(
            scroll.node(),
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        tree.append(at, scroll.node());
        Ok(Self(Rc::new(MixerInner {
            scroll,
            names,
            rows,
            empty,
        })))
    }
}

impl Sheet for Mixer {
    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all = Vec::new();
        keep(&me.scroll, &mut all);
        if let Some(e) = &me.empty {
            keep(e, &mut all);
        }
        for (name, (_, mute, slider, percent)) in me.names.iter().zip(&me.rows) {
            keep(name, &mut all);
            keep(mute, &mut all);
            keep(slider, &mut all);
            keep(percent, &mut all);
        }
        all
    }

    fn changed(&self, shared: &Shared, what: Changed) -> Result<()> {
        if !matches!(what, Changed::All | Changed::Apps) {
            return Ok(());
        }
        let apps = shared.apps.borrow().clone();
        let me = &self.0;
        let pids: Vec<u32> = apps.iter().map(|a| a.pid).collect();
        let built: Vec<u32> = me.rows.iter().map(|r| r.0).collect();
        if pids != built {
            island::rebuild();
            return Ok(());
        }
        for (app, (_, mute, slider, percent)) in apps.iter().zip(&me.rows) {
            if !slider.dragged() {
                slider.set_value(f64::from(app.volume))?;
            }
            percent.set_text(&self::percent(f64::from(app.volume)))?;
            mute.set_icon(if app.muted {
                Icon::VolumeX
            } else {
                Icon::Volume2
            })?;
        }
        Ok(())
    }

    fn first(&self) -> Option<NodeId> {
        self.0.rows.first().map(|r| r.2.node())
    }

    fn scrolls(&self) -> Option<NodeId> {
        Some(self.0.scroll.node())
    }
}

/// The to-do list: a field that adds with Enter, a check for each row,
/// and a button that clears the done ones; kept in its file.
#[derive(Clone)]
struct Todo(Rc<TodoInner>);

struct TodoInner {
    field: TextField,
    clear: Button,
    scroll: ScrollView,
    checks: Vec<Checkbox>,
    empty: Option<Value>,
}

impl Todo {
    fn new(cx: &Rc<Context>, tree: &mut Tree, at: NodeId, shared: &Shared) -> Result<Self> {
        let rows = shared.todos().rows.clone();
        let col = column(tree, vanta_ui::tokens::space::SCALE[2]);
        tree.append(at, col);
        let top = row(tree, vanta_ui::tokens::space::SCALE[2]);
        tree.append(col, top);
        let field = TextField::new(cx, tree, tr("New to-do"), tr("Type and press Enter"))?;
        field.set_max(vanta_core::island::TODO_MAX_CHARS);
        tree.set_props(field.node(), Props::fixed(t::INNER - 32.0 - 8.0, 32.0));
        field.on_submit(|text| {
            let shared = island::shared();
            if shared.todos().add(&text) {
                shared.save_todos();
                island::rebuild_keeping_field();
            }
        });
        let clear = IconButton::new(
            cx,
            tree,
            Icon::BrushCleaning,
            tr("Clear the done ones"),
            Variant::Ghost,
        )?;
        clear.on_invoke(|| {
            let shared = island::shared();
            shared.todos().clear_done();
            shared.save_todos();
            island::rebuild();
        });
        tree.append(top, field.node());
        tree.append(top, clear.node());
        let list = column(tree, 0.0);
        let mut checks = Vec::new();
        let mut empty = None;
        if rows.is_empty() {
            let v = Value::new(cx, tree, tr("Nothing to do"), Style::BODY, TEXT_SECONDARY);
            tree.append(list, v.node());
            empty = Some(v);
        }
        for (i, r) in rows.iter().enumerate() {
            let check = Checkbox::new(cx, tree, &r.text)?
                .checked(if r.done { Checked::On } else { Checked::Off })
                .struck(r.done);
            check.on_change(move |_| {
                let shared = island::shared();
                shared.todos().toggle(i);
                shared.save_todos();
                shared.changed(Changed::All);
            });
            tree.append(list, check.node());
            checks.push(check);
        }
        let scroll = ScrollView::new(cx, tree, list, tr("To-do"))?;
        tree.set_props(
            scroll.node(),
            Props::fixed(t::INNER, t::CONTENT - 32.0 - 8.0),
        );
        tree.append(col, scroll.node());
        clear.set_enabled(rows.iter().any(|r| r.done))?;
        Ok(Self(Rc::new(TodoInner {
            field,
            clear,
            scroll,
            checks,
            empty,
        })))
    }
}

impl Sheet for Todo {
    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all = Vec::new();
        keep(&me.field, &mut all);
        keep(&me.clear, &mut all);
        keep(&me.scroll, &mut all);
        if let Some(e) = &me.empty {
            keep(e, &mut all);
        }
        for c in &me.checks {
            keep(c, &mut all);
        }
        all
    }

    fn changed(&self, shared: &Shared, what: Changed) -> Result<()> {
        if what != Changed::All {
            return Ok(());
        }
        let todos = shared.todos();
        for (check, row) in self.0.checks.iter().zip(&todos.rows) {
            check.set_struck(row.done)?;
        }
        self.0.clear.set_enabled(todos.rows.iter().any(|r| r.done))
    }

    fn first(&self) -> Option<NodeId> {
        Some(self.0.field.node())
    }

    fn scrolls(&self) -> Option<NodeId> {
        Some(self.0.scroll.node())
    }
}

/// The focus timer: a ring, what is left and of which phase, start or
/// pause, skip and reset.
#[derive(Clone)]
struct Focus(Rc<FocusInner>);

struct FocusInner {
    ring: ProgressRing,
    face: Painted,
    start: Button,
    skip: Button,
    reset: Button,
}

impl Focus {
    fn new(cx: &Rc<Context>, tree: &mut Tree, at: NodeId, shared: &Rc<Shared>) -> Result<Self> {
        let r = tree.add(
            Kind::Stack(
                Stack::row()
                    .gap(t::RING_GAP)
                    .align(Align::Center)
                    .justify(Justify::Center),
            ),
            Props::aligned(Align::Stretch, Align::Center),
        );
        tree.append(at, r);
        let dial = tree.add(Kind::Overlay, Props::default());
        tree.append(r, dial);
        let ring = ProgressRing::new(cx, tree, tr("Focus timer"), t::RING, Some(0.0))?;
        tree.append(dial, ring.node());
        let face = Painted::new(
            cx,
            tree,
            Some(t::RING),
            t::RING,
            paint(shared, |shared, cx, dc, (w, h)| {
                let now = island::now();
                let timer = shared.timer();
                let left = clock(timer.left(now));
                let phase = match timer.phase {
                    Phase::Focus => trf("Focus {}", &[&timer.round]),
                    Phase::Rest => tr("Break").to_owned(),
                };
                drop(timer);
                let centred = Para::new(cx.direction)
                    .single_line()
                    .align(TextAlign::Center);
                let time = cx.text.layout(&left, Style::TITLE, centred, w)?;
                let label = cx.text.layout(&phase, Style::CAPTION, centred, w)?;
                let all = time.size().h + label.size().h;
                let y = (h - all) / 2.0;
                time.draw(dc, 0.0, y, cx.colour(TEXT_PRIMARY))?;
                label.draw(dc, 0.0, y + time.size().h, cx.colour(TEXT_SECONDARY))
            }),
        )?;
        tree.append(dial, face.node());
        // The buttons as wide as the room beside the ring (the Arabic
        // labels are the wider).
        let buttons = column(tree, vanta_ui::tokens::space::SCALE[2]);
        tree.set_props(
            buttons,
            Props::fixed(
                t::INNER - t::RING - t::RING_GAP,
                3.0 * 32.0 + 2.0 * vanta_ui::tokens::space::SCALE[2],
            ),
        );
        tree.append(r, buttons);
        let start = Button::new(cx, tree, tr("Start"), Variant::Primary)?.icon(Icon::Play);
        start.on_invoke(|| {
            let shared = island::shared();
            {
                let mut timer = shared.timer();
                if timer.running() {
                    timer.pause(island::now());
                } else {
                    timer.start(island::now());
                }
            }
            island::timer_changed();
        });
        let skip = Button::new(cx, tree, tr("Skip"), Variant::Secondary)?.icon(Icon::SkipForward);
        skip.on_invoke(|| {
            island::shared().timer().skip(island::now());
            island::timer_changed();
        });
        let reset = Button::new(cx, tree, tr("Reset"), Variant::Secondary)?.icon(Icon::RotateCcw);
        reset.on_invoke(|| {
            island::shared().timer().stop();
            island::timer_changed();
        });
        for b in [&start, &skip, &reset] {
            tree.append(buttons, b.node());
        }
        Ok(Self(Rc::new(FocusInner {
            ring,
            face,
            start,
            skip,
            reset,
        })))
    }
}

impl Sheet for Focus {
    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all = Vec::new();
        keep(&me.ring, &mut all);
        keep(&me.face, &mut all);
        keep(&me.start, &mut all);
        keep(&me.skip, &mut all);
        keep(&me.reset, &mut all);
        all
    }

    fn changed(&self, shared: &Shared, what: Changed) -> Result<()> {
        if !matches!(what, Changed::All | Changed::Timer | Changed::Second) {
            return Ok(());
        }
        let me = &self.0;
        let now = island::now();
        let (progress, running, left, phase, round) = {
            let timer = shared.timer();
            (
                timer.progress(now),
                timer.running(),
                timer.left(now),
                timer.phase,
                timer.round,
            )
        };
        me.ring.set_value(Some(f64::from(progress)))?;
        me.face.repaint()?;
        let phase = match phase {
            Phase::Focus => trf("Focus {}", &[&round]),
            Phase::Rest => tr("Break").to_owned(),
        };
        me.face.name(&format!("{}, {}", clock(left), phase));
        if what != Changed::Second {
            me.start
                .set_label(if running { tr("Pause") } else { tr("Start") })?;
            me.start
                .set_icon(if running { Icon::Pause } else { Icon::Play })?;
        }
        Ok(())
    }

    fn first(&self) -> Option<NodeId> {
        Some(self.0.start.node())
    }
}

/// The accessories' batteries, where Windows has them.
#[derive(Clone)]
struct Devices(Rc<DevicesInner>);

struct DevicesInner {
    scroll: ScrollView,
    rows: Vec<Painted>,
    empty: Painted,
    ids: Vec<String>,
}

/// The battery's share, drawn as the reference's: a bar, red when low.
fn battery_colour(percent: u8, cx: &Context) -> vanta_ui::tokens::Color {
    let low = percent < t::BATTERY_LOW;
    cx.seen(status(if low { DANGER } else { OK }, cx.theme))
}

impl Devices {
    /// The devices shown: those whose battery Windows reads.
    fn shown(snapshot: &accessories::Snapshot) -> Vec<accessories::Device> {
        snapshot
            .devices
            .iter()
            .filter(|d| d.percent.is_some())
            .cloned()
            .collect()
    }

    fn new(cx: &Rc<Context>, tree: &mut Tree, at: NodeId, shared: &Rc<Shared>) -> Result<Self> {
        let devices = Self::shown(&shared.accessories.borrow());
        let col = column(tree, 0.0);
        let empty = Painted::new(
            cx,
            tree,
            None,
            if devices.is_empty() { t::CONTENT } else { 0.0 },
            paint(shared, |shared, cx, dc, (w, h)| {
                let state = shared.accessories.borrow().state;
                let text = match state {
                    accessories::State::Loading => tr("Looking for accessories…"),
                    accessories::State::Unavailable => tr("Windows does not list the accessories"),
                    accessories::State::Ready => tr("No accessory reports its battery"),
                };
                let centred = Para::new(cx.direction).align(TextAlign::Center);
                let lay = cx.text.layout(text, Style::BODY, centred, w)?;
                lay.draw(dc, 0.0, (h - lay.size().h) / 2.0, cx.colour(TEXT_SECONDARY))
            }),
        )?;
        tree.append(col, empty.node());
        let mut rows = Vec::new();
        for (i, d) in devices.iter().enumerate() {
            let p = Painted::new(
                cx,
                tree,
                None,
                t::DEVICE_ROW,
                paint(shared, move |shared, cx, dc, (w, h)| {
                    let all = Devices::shown(&shared.accessories.borrow());
                    let Some(d) = all.get(i) else {
                        return Ok(());
                    };
                    let rtl = cx.direction == vanta_ui::layout::Direction::Rtl;
                    let at = |x: f32, w2: f32| if rtl { w - x - w2 } else { x };
                    let s = 16.0;
                    let glyph = match d.kind {
                        accessories::Kind::Headset => Icon::Headphones,
                        accessories::Kind::Mouse => Icon::Mouse,
                        accessories::Kind::Keyboard => Icon::Keyboard,
                    };
                    icon::draw(
                        dc,
                        glyph,
                        (at(0.0, s), (h - s) / 2.0),
                        s,
                        cx.colour(TEXT_SECONDARY),
                        cx.direction,
                    )?;
                    let percent = d.percent.unwrap_or(0);
                    // A text stands in the width it was laid out in, at that
                    // width's own start or end: it is put there by the width,
                    // not by what it takes of it.
                    let figure = cx.text.layout(
                        &self::percent(f64::from(percent)),
                        Style::CAPTION,
                        Para::new(cx.direction).single_line().align(TextAlign::End),
                        t::FIGURE,
                    )?;
                    figure.draw(
                        dc,
                        at(w - t::FIGURE, t::FIGURE),
                        (h - figure.size().h) / 2.0,
                        cx.colour(TEXT_SECONDARY),
                    )?;
                    let bar_x = w - t::FIGURE - 8.0 - t::BATTERY_BAR;
                    let y = (h - t::BATTERY_THICK) / 2.0;
                    rounded(
                        dc,
                        (
                            at(bar_x, t::BATTERY_BAR),
                            y,
                            t::BATTERY_BAR,
                            t::BATTERY_THICK,
                        ),
                        t::BATTERY_THICK / 2.0,
                        cx.colour(FILL_STRONG),
                    )?;
                    let filled = t::BATTERY_BAR * f32::from(percent.min(100)) / 100.0;
                    let fx = if rtl {
                        at(bar_x, t::BATTERY_BAR) + t::BATTERY_BAR - filled
                    } else {
                        bar_x
                    };
                    rounded(
                        dc,
                        (fx, y, filled, t::BATTERY_THICK),
                        t::BATTERY_THICK / 2.0,
                        battery_colour(percent, cx),
                    )?;
                    let name_w = bar_x - s - 8.0 - 8.0;
                    let name = line(cx, &d.name, Style::BODY, name_w)?;
                    name.draw(
                        dc,
                        at(s + 8.0, name_w),
                        (h - name.size().h) / 2.0,
                        cx.colour(TEXT_PRIMARY),
                    )
                }),
            )?;
            p.name(&format!(
                "{}, {}",
                d.name,
                percent(f64::from(d.percent.unwrap_or(0)))
            ));
            tree.append(col, p.node());
            rows.push(p);
        }
        let scroll = ScrollView::new(cx, tree, col, tr("Accessories"))?;
        tree.set_props(
            scroll.node(),
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        tree.append(at, scroll.node());
        Ok(Self(Rc::new(DevicesInner {
            scroll,
            rows,
            empty,
            ids: devices.into_iter().map(|d| d.id).collect(),
        })))
    }
}

impl Sheet for Devices {
    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all = Vec::new();
        keep(&me.scroll, &mut all);
        keep(&me.empty, &mut all);
        for r in &me.rows {
            keep(r, &mut all);
        }
        all
    }

    fn changed(&self, shared: &Shared, what: Changed) -> Result<()> {
        if !matches!(what, Changed::All | Changed::Accessories) {
            return Ok(());
        }
        let me = &self.0;
        let devices = Self::shown(&shared.accessories.borrow());
        let ids: Vec<String> = devices.iter().map(|d| d.id.clone()).collect();
        if ids != me.ids {
            island::rebuild();
            return Ok(());
        }
        for (row, d) in me.rows.iter().zip(&devices) {
            row.name(&format!(
                "{}, {}",
                d.name,
                percent(f64::from(d.percent.unwrap_or(0)))
            ));
            row.repaint()?;
        }
        me.empty.repaint()
    }

    fn scrolls(&self) -> Option<NodeId> {
        Some(self.0.scroll.node())
    }
}

/// Quick actions: what the island can do at once. The capture's (save
/// the replay, record, a screenshot) come with the capture (`05`).
#[derive(Clone)]
struct Actions(Rc<ActionsInner>);

struct ActionsInner {
    /// Windows' do not disturb, where Windows lets it be read; a
    /// sample's is off.
    quiet: Option<Toggle>,
    overlay: Button,
}

impl Actions {
    fn new(cx: &Rc<Context>, tree: &mut Tree, at: NodeId, shared: &Shared) -> Result<Self> {
        let list = column(tree, vanta_ui::tokens::space::SCALE[3]);
        tree.append(at, list);
        let now = if shared.sample {
            Some(false)
        } else {
            vanta_shell::quiet::is_on()
        };
        let quiet = match now {
            Some(on) => {
                let toggle = Toggle::new(cx, tree, tr("Do not disturb"))?.on(on);
                let weak = toggle.downgrade();
                toggle.on_change(move |on| {
                    if let Err(e) = vanta_shell::quiet::set(on) {
                        crate::log::error("do not disturb", &e);
                    }
                    // As Windows has it now.
                    if let (Some(t), Some(now)) = (weak.upgrade(), vanta_shell::quiet::is_on()) {
                        let _ = t.set_on(now);
                    }
                });
                tree.append(list, toggle.node());
                Some(toggle)
            }
            None => None,
        };
        let grid = tree.add(
            Kind::Stack(
                Stack::row()
                    .gap(vanta_ui::tokens::space::SCALE[2])
                    .align(Align::Start)
                    .wrap(vanta_ui::tokens::space::SCALE[2]),
            ),
            Props::aligned(Align::Stretch, Align::Start),
        );
        tree.append(list, grid);
        let overlay =
            Button::new(cx, tree, tr("Hide the overlay"), Variant::Secondary)?.icon(Icon::Gauge);
        overlay.on_invoke(|| {
            island::close();
            let off = super::App::running().map_or(Ok(()), |app| app.set_overlay(false));
            if let Err(e) = off {
                crate::log::error("island", &e);
            }
        });
        tree.append(grid, overlay.node());
        Ok(Self(Rc::new(ActionsInner { quiet, overlay })))
    }
}

impl Sheet for Actions {
    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let mut all = Vec::new();
        if let Some(q) = &self.0.quiet {
            keep(q, &mut all);
        }
        keep(&self.0.overlay, &mut all);
        all
    }

    fn changed(&self, _shared: &Shared, _what: Changed) -> Result<()> {
        Ok(())
    }

    /// Shown: do not disturb as Windows has it now (the notification
    /// centre may have changed it).
    fn front(&self, shared: &Shared, on: bool) {
        let Some(q) = self.0.quiet.as_ref().filter(|_| on && !shared.sample) else {
            return;
        };
        if let Some(now) = vanta_shell::quiet::is_on().filter(|now| *now != q.is_on()) {
            let _ = q.set_on(now);
        }
    }

    fn first(&self) -> Option<NodeId> {
        Some(
            self.0
                .quiet
                .as_ref()
                .map_or(self.0.overlay.node(), Widget::node),
        )
    }
}

/// A reading's value for the System page's line: the first number of its
/// cell.
pub fn system_values(r: &Readings) -> Vec<(Metric, f64)> {
    Metric::ALL
        .iter()
        .filter_map(|&m| face::value(r, m).map(|v| (m, v)))
        .collect()
}

/// System: the overlay's readings, large, each with its last minute.
#[derive(Clone)]
struct System(Rc<SystemInner>);

struct SystemInner {
    scroll: ScrollView,
    tiles: Vec<(Metric, Painted, Sparkline)>,
    empty: Option<Value>,
    /// In front: the readings are drawn as they come, else when it is
    /// shown.
    front: Cell<bool>,
}

impl System {
    fn new(cx: &Rc<Context>, tree: &mut Tree, at: NodeId, shared: &Rc<Shared>) -> Result<Self> {
        let rows = shared.rows();
        let grid = column(tree, vanta_ui::tokens::space::SCALE[1]);
        let text_w = t::INNER - t::LINE_WIDTH - 8.0;
        let mut tiles = Vec::new();
        let mut empty = None;
        if rows.is_empty() {
            let v = Value::new(
                cx,
                tree,
                tr("The overlay shows no reading"),
                Style::BODY,
                TEXT_SECONDARY,
            );
            tree.append(grid, v.node());
            empty = Some(v);
        }
        for (i, (m, _)) in rows.iter().enumerate() {
            let tile = row(tree, vanta_ui::tokens::space::SCALE[2]);
            tree.append(grid, tile);
            let text = Painted::new(
                cx,
                tree,
                Some(text_w),
                t::TILE,
                paint(shared, move |shared, cx, dc, (w, _)| {
                    let rows = shared.rows();
                    let Some((_, cell)) = rows.get(i) else {
                        return Ok(());
                    };
                    let label = line(cx, &cell.label, Style::CAPTION, w)?;
                    label.draw(dc, 0.0, 0.0, cx.colour(TEXT_SECONDARY))?;
                    let value: String = cell
                        .parts
                        .iter()
                        .map(|p| format!("{}{}", p.prefix, with_unit(&p.number, &p.unit)))
                        .collect::<Vec<_>>()
                        .join("  ");
                    let colour = match cell.parts.first().map(|p| p.tone) {
                        Some(Tone::Warn) => cx.seen(status(vanta_ui::tokens::WARN, cx.theme)),
                        Some(Tone::Danger) => cx.seen(status(DANGER, cx.theme)),
                        Some(Tone::Own([r, g, b])) => cx.seen(vanta_ui::tokens::Color::rgb(
                            u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b),
                        )),
                        _ => cx.colour(TEXT_PRIMARY),
                    };
                    let figure = line(cx, &value, Style::TITLE, w)?;
                    figure.draw(dc, 0.0, 16.0, colour)
                }),
            )?;
            tree.append(tile, text.node());
            let spark = Sparkline::new(cx, tree, &face::label_of(*m))?.capacity(t::HISTORY);
            tree.set_props(spark.node(), Props::fixed(t::LINE_WIDTH, t::TILE_LINE));
            tree.append(tile, spark.node());
            tiles.push((*m, text, spark));
        }
        let scroll = ScrollView::new(cx, tree, grid, tr("Readings"))?;
        tree.set_props(
            scroll.node(),
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        tree.append(at, scroll.node());
        Ok(Self(Rc::new(SystemInner {
            scroll,
            tiles,
            empty,
            front: Cell::new(false),
        })))
    }
}

impl Sheet for System {
    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all = Vec::new();
        keep(&me.scroll, &mut all);
        if let Some(e) = &me.empty {
            keep(e, &mut all);
        }
        for (_, text, spark) in &me.tiles {
            keep(text, &mut all);
            keep(spark, &mut all);
        }
        all
    }

    fn changed(&self, shared: &Shared, what: Changed) -> Result<()> {
        match what {
            Changed::All | Changed::Readings if self.0.front.get() => self.update(shared),
            _ => Ok(()),
        }
    }

    fn front(&self, shared: &Shared, on: bool) {
        self.0.front.set(on);
        if on {
            if let Err(e) = self.update(shared) {
                crate::log::error("island", &e);
            }
        }
    }

    fn scrolls(&self) -> Option<NodeId> {
        Some(self.0.scroll.node())
    }
}

impl System {
    /// The readings and their lines as they are now.
    fn update(&self, shared: &Shared) -> Result<()> {
        let me = &self.0;
        let rows = shared.rows();
        let metrics: Vec<Metric> = rows.iter().map(|r| r.0).collect();
        let built: Vec<Metric> = me.tiles.iter().map(|t| t.0).collect();
        if metrics != built {
            island::rebuild();
            return Ok(());
        }
        let history = shared.history.borrow();
        for ((m, text, spark), (_, cell)) in me.tiles.iter().zip(&rows) {
            text.name(&format!(
                "{} {}",
                cell.label,
                cell.parts
                    .iter()
                    .map(|p| with_unit(&p.number, &p.unit))
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
            text.repaint()?;
            if let Some((_, q)) = history.iter().find(|(k, _)| k == m) {
                let values: Vec<f64> = q.iter().copied().collect();
                spark.set_values(&values)?;
            }
        }
        Ok(())
    }
}
