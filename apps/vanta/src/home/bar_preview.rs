//! The Aesthetics page's preview of the bar (`04` S1.8, S7): a small
//! desktop drawn by code, and on it a bar drawn by the bars' own painters
//! ([`super::bar_parts`]) from the look and layout being set, so the stage
//! shows what the bars show. Its apps are pictures of no app: an app
//! pinned and not running, two running, the one in front with two
//! windows, and one more running.
//!
//! The clock is there too (`04` S2), drawn by the bars' own painter at
//! its end of the bar ([`super::clock`]): at each tick it is drawn again
//! and its flip cards turn, and a change of its options draws it again.
//! So is the weather (`04` S3), where the bar has it: beside the clock
//! when they share a zone, at the zone's end otherwise (the stage draws
//! no other element); a new reading or option draws the bar again.
//!
//! It answers the pointer as the bars do: magnifying, the apps under it
//! grow and make room ([`super::bar_magnify`]); hidden always, the bar
//! leaves its edge but for two pixels, comes back while the pointer is
//! where it rests (the stage has no edge to touch) and leaves
//! [`DELAY`] after the pointer does ([`super::bar_hide`]). Smart hiding
//! keeps it: nothing on the stage's desktop reaches under it.
//!
//! The island rests on its desktop too (`04` S7): the overlay's plate as
//! the overlay draws it ([`super::overlay::staged`]), with the theme
//! behind it. A kit's card ([`Preview::card`]) shows the kit's settings:
//! its bar, its clock and weather drawn by their painters as if they were
//! saved, its plate and theme, on a desktop in its accent; it is still.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use vanta_core::settings::Settings;

use vanta_core::bar_look::{self, BarLook, Hide, Labels, Mark, MarkSide};
use vanta_ui::glass::{Backdrop, Plate as GlassPlate};
use vanta_ui::layout::Size;
use vanta_ui::motion::Animated;
use vanta_ui::surface::d2d;
use vanta_ui::tokens::{radius, Color, Theme, BG_INSET, BG_RAISED, LINE_SUBTLE, TEXT_SECONDARY};
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::{rect, Context, Look};
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
};
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use super::bar_apps::{named_width, NAME_END, NAME_GAP};
use super::bar_hide::{DELAY, REVEAL};
use super::bar_layout::{ClockAt, Element, Layout, Zone};
use super::bar_magnify::{self, Band};
use super::bar_parts::{self, Metrics};

/// How wide a desktop the stage shows at the bar's own size, DIP: a wider
/// stage shows it larger, a narrower smaller, down to half.
const SCREEN: f32 = 960.0;
/// The narrowest screen a bar's apps and a clock of one line fit on.
const LEAST: f32 = 640.0;
/// The apps: running (with windows) and in front.
const APPS: [(usize, bool); 5] = [(0, false), (1, false), (2, true), (1, false), (1, false)];
/// A picture of an app's icon: its corners, a share of its side (a chip's
/// corners on an icon of Windows' size).
const ICON_CORNERS: f32 = radius::XS / bar_look::windows::ICON as f32;
/// The pictures of its apps' names, DIPs: lines as long as short names
/// in the bar's caption style, as high as its small letters.
const NAMES: [f32; 5] = [72.0, 48.0, 88.0, 56.0, 64.0];
const NAME_LINE: f32 = 6.0;

/// The preview (see the module). Cloning gives another handle to it.
#[derive(Clone)]
pub struct Preview(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    stage: PreviewStage,
    /// What hears the clock and the weather for it.
    hears: Cell<Option<(u64, u64)>>,
    /// What hiding slides: the bar.
    slide: Animated,
    bar: ContainerVisual,
    /// The look and layout it shows.
    shows: RefCell<(BarLook, Layout)>,
    /// Its glass plates, kept while they show.
    kept: RefCell<Vec<GlassPlate>>,
    /// Its apps, which magnifying moves.
    apps: RefCell<Vec<Moving>>,
    /// Where the bar is on the stage.
    rest: Cell<Rest>,
    /// The pointer over the stage, DIPs from its top left.
    pointer: Cell<Option<(f32, f32)>>,
    hidden: Cell<bool>,
    /// Counts the waits to hide: only the last one hides it.
    waiting: Cell<u32>,
    /// Not drawn yet: a hidden bar is hidden at once.
    first: Cell<bool>,
    /// What its bar is drawn with when the look draws it in the other
    /// mode than the page's ([`bar_parts::theme`]).
    bar_cx: RefCell<Option<Rc<Context>>>,
    /// Each app's icon's scale now (tests).
    scales: RefCell<Vec<f32>>,
    /// The clock as drawn, when the bar shows it.
    clock: RefCell<Option<Clock>>,
    /// The weather as drawn, when the bar shows it.
    weather: RefCell<Option<Weather>>,
    /// A kit's settings, which it shows in place of the saved ones.
    own: Option<Rc<Settings>>,
    /// What holds the island's plate, and the plate.
    desk: ContainerVisual,
    plate: RefCell<Option<super::overlay::Staged>>,
}

/// Runs `f` with `own`'s clock and weather taken for the saved ones, or
/// as they are saved.
fn as_own<T>(own: Option<&Settings>, f: impl FnOnce() -> T) -> T {
    match own {
        Some(s) => super::clock::as_if(&s.clock, || super::weather::as_if(&s.weather, f)),
        None => f(),
    }
}

/// The weather on the preview's bar: kept while it shows.
struct Weather {
    _text: vanta_ui::widgets::Drawing,
    _picture: Option<vanta_ui::widgets::Drawing>,
    _glass: Option<GlassPlate>,
    /// Where it is on the stage's screen, and how wide (tests).
    x: f32,
    width: f32,
}

/// The clock on the preview's bar.
struct Clock {
    drawing: vanta_ui::widgets::Drawing,
    holder: ContainerVisual,
    cx: Rc<Context>,
    at: ClockAt,
    /// Its width and the bar's depth, DIP; and whether its screen edge
    /// is on the left.
    width: f32,
    depth: f32,
    outer_left: bool,
    /// Where it is on the stage's screen (tests).
    x: f32,
    /// The clock as it was drawn, and its glass plate.
    shown: vanta_core::clock::Clock,
    _glass: Option<super::clock::Glass>,
}

/// An app of the preview: it and its icon, and where they rest.
struct Moving {
    app: Animated,
    icon: Animated,
    /// The app's place in the bar.
    at: (f32, f32),
    /// Its icon's middle along the bar.
    centre: f32,
}

/// Where the bar is on the stage.
#[derive(Clone, Copy, Default)]
struct Rest {
    /// The bar's scale on the stage.
    k: f32,
    /// The strip it rests in, from its top to its foot, stage DIPs.
    strip: (f32, f32),
    /// How far it slides to hide, stage DIPs.
    away: f32,
    /// The apps' row from its start to its end, along the bar.
    row: (f32, f32),
}

/// How large the desktop is drawn on a stage `w` DIPs wide. On a narrow one
/// (a kit's card, the tour's small pictures) all of it is smaller: the
/// clock and the apps keep off each other.
fn scale(w: f32) -> f32 {
    (w / SCREEN).clamp(0.5, 1.0).min(w / LEAST)
}

impl Drop for Inner {
    /// Eleven are made each time the settings window opens, and the weather
    /// may never change: they would be called gone only then.
    fn drop(&mut self) {
        if let Some((ticks, readings)) = self.hears.take() {
            super::clock::forget(ticks);
            super::weather::forget(readings);
        }
    }
}

impl Preview {
    /// The preview on `stage`, showing `look` laid out as `layout`.
    pub fn new(
        cx: &Rc<Context>,
        stage: &PreviewStage,
        look: BarLook,
        layout: Layout,
    ) -> Result<Self> {
        Self::make(cx, stage, look, layout, None)
    }

    /// A kit's card (`04` S7): the desktop as `s`, a kit put on, would
    /// show it, drawn with `cx`, whose accent is the kit's. It does not
    /// answer the pointer: its card does.
    pub fn card(cx: &Rc<Context>, stage: &PreviewStage, s: Settings) -> Result<Self> {
        let look = s.bar_look.clone();
        let layout = Layout::from_settings(&s);
        Self::make(cx, stage, look, layout, Some(Rc::new(s)))
    }

    fn make(
        cx: &Rc<Context>,
        stage: &PreviewStage,
        look: BarLook,
        layout: Layout,
        own: Option<Rc<Settings>>,
    ) -> Result<Self> {
        let c = cx.ui.compositor();
        let desk = c.CreateContainerVisual()?;
        stage.content().Children()?.InsertAtTop(&desk)?;
        let slide = c.CreateContainerVisual()?;
        stage.content().Children()?.InsertAtTop(&slide)?;
        let follows = own.is_none();
        let bar = c.CreateContainerVisual()?;
        slide.Children()?.InsertAtTop(&bar)?;
        let me = Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            stage: stage.clone(),
            hears: Cell::new(None),
            slide: Animated::new(cx.motion(), &slide.cast()?)?,
            bar,
            shows: RefCell::new((look, layout)),
            kept: RefCell::default(),
            apps: RefCell::default(),
            rest: Cell::new(Rest::default()),
            pointer: Cell::new(None),
            hidden: Cell::new(false),
            waiting: Cell::new(0),
            first: Cell::new(true),
            bar_cx: RefCell::default(),
            scales: RefCell::default(),
            clock: RefCell::default(),
            weather: RefCell::default(),
            own,
            desk,
            plate: RefCell::default(),
        }));
        // The clock's ticks and changes, while the preview lives.
        let weak = Rc::downgrade(&me.0);
        super::clock::start(&cx.ui);
        let ticks = super::clock::listen(move |turned| {
            let Some(me) = weak.upgrade() else {
                return false;
            };
            if let Err(e) = Preview(me).ticked(turned) {
                crate::log::error("bar preview", &e);
            }
            true
        });
        // The weather's readings and changes, while the preview lives.
        let weak = Rc::downgrade(&me.0);
        super::weather::start(&cx.ui);
        let readings = super::weather::listen(move || {
            let Some(me) = weak.upgrade() else {
                return false;
            };
            if let Err(e) = Preview(me).draw() {
                crate::log::error("bar preview", &e);
            }
            true
        });
        me.0.hears.set(Some((ticks, readings)));
        let theme = cx.theme;
        let accent = cx.accent;
        stage.paint(move |dc, size| desktop(dc, size, theme, accent))?;
        let weak = Rc::downgrade(&me.0);
        stage.on_size(move |_| {
            if let Some(me) = weak.upgrade() {
                if let Err(e) = Preview(me).draw() {
                    crate::log::error("bar preview", &e);
                }
            }
        });
        if follows {
            let weak = Rc::downgrade(&me.0);
            stage.on_pointer(move |p| {
                if let Some(me) = weak.upgrade() {
                    if let Err(e) = Preview(me).pointer(p) {
                        crate::log::error("bar preview", &e);
                    }
                }
            });
        }
        Ok(me)
    }

    /// Whether the island's plate shows on its desktop (tests).
    pub fn plate_shown(&self) -> bool {
        self.0.plate.borrow().is_some()
    }

    /// The look it shows now (tests).
    pub fn look(&self) -> BarLook {
        self.0.shows.borrow().0.clone()
    }

    /// The layout it shows now (tests).
    pub fn layout(&self) -> Layout {
        self.0.shows.borrow().1.clone()
    }

    /// Whether its bar is hidden (tests).
    pub fn hidden(&self) -> bool {
        self.0.hidden.get()
    }

    /// Its apps' icons' scales, magnified or 1 (tests).
    pub fn scales(&self) -> Vec<f32> {
        self.0.scales.borrow().clone()
    }

    /// Where an app's icon rests on the stage, DIPs from its top left
    /// (tests).
    pub fn app_at(&self, i: usize) -> Option<(f32, f32)> {
        let rest = self.0.rest.get();
        self.0
            .apps
            .borrow()
            .get(i)
            .map(|a| (a.centre * rest.k, (rest.strip.0 + rest.strip.1) / 2.0))
    }

    /// Where the clock is on the stage's screen, and how wide, DIPs from
    /// its left (tests).
    pub fn clock_at(&self) -> Option<(f32, f32)> {
        self.0.clock.borrow().as_ref().map(|c| (c.x, c.width))
    }

    /// Where the weather is on the stage's screen, and how wide, DIPs
    /// from its left (tests).
    pub fn weather_at(&self) -> Option<(f32, f32)> {
        self.0.weather.borrow().as_ref().map(|w| (w.x, w.width))
    }

    /// The clock ticked or changed: drawn again, or the whole bar when
    /// it moved or changed its width.
    fn ticked(&self, turned: Option<&[String]>) -> Result<()> {
        let own = self.0.own.clone();
        as_own(own.as_deref(), || self.ticked_as_shown(turned))
    }

    fn ticked_as_shown(&self, turned: Option<&[String]>) -> Result<()> {
        let moved = {
            let clock = self.0.clock.borrow();
            match clock.as_ref() {
                Some(c) => {
                    let now = super::clock::settings();
                    c.at != super::clock::at()
                        || (super::clock::width(&c.cx, c.depth) - c.width).abs() > 0.01
                        || (c.shown.plate, c.shown.plate_padding, c.shown.plate_radius)
                            != (now.plate, now.plate_padding, now.plate_radius)
                }
                None => super::clock::at() != ClockAt::Off,
            }
        };
        if moved {
            return self.draw();
        }
        if let Some(c) = self.0.clock.borrow().as_ref() {
            c.drawing.repaint()?;
            if let Some(from) = turned {
                super::clock::turn(&c.cx, &c.holder, c.depth, c.outer_left, from)?;
            }
        }
        Ok(())
    }

    /// The clock at its end of the bar, as the bars place it: the bar
    /// `bar_w` wide from `inset`, at `bar_y`, its apps' row `row`.
    #[allow(clippy::too_many_arguments)]
    fn draw_clock(
        &self,
        cx: &Rc<Context>,
        layout: &Layout,
        m: &Metrics,
        (inset, bar_y, bar_w): (f32, f32, f32),
        screen_w: f32,
        row: (f32, f32),
        rtl: bool,
    ) -> Result<()> {
        let at = super::clock::at();
        let zones = layout
            .zones(super::bar_apps::start_aligned())
            .with_clock(at);
        let Some((zone, _)) = zones.find(Element::Clock) else {
            *self.0.clock.borrow_mut() = None;
            return Ok(());
        };
        let depth = m.depth;
        let width = super::clock::width(cx, depth);
        let (start, end) = layout.room_in(&zones, zone, depth, m.plate);
        let x = match (zone, rtl) {
            (Zone::Leading, false) => inset + start,
            (Zone::Leading, true) => inset + bar_w - start - width,
            (Zone::Trailing, false) => inset + bar_w - end - width,
            (Zone::Trailing, true) => inset + end,
            (Zone::Centre, false) => row.1,
            (Zone::Centre, true) => row.0 - width,
        };
        let outer_left = x + width / 2.0 < screen_w / 2.0;
        let holder = cx.ui.compositor().CreateContainerVisual()?;
        holder.SetOffset(Vector3 {
            X: x,
            Y: bar_y,
            Z: 0.0,
        })?;
        self.0.bar.Children()?.InsertAtTop(&holder)?;
        let paint_cx = Rc::clone(cx);
        let own = self.0.own.clone();
        let drawing = vanta_ui::widgets::Drawing::new(
            cx,
            &holder,
            (width, depth),
            Box::new(move |dc, size| {
                as_own(own.as_deref(), || {
                    super::clock::paint(&paint_cx, dc, size.Height, outer_left)
                })
            }),
        )?;
        let glass = super::clock::glass(
            cx,
            &holder,
            depth,
            outer_left,
            Backdrop::Window,
            drawing.visual(),
        )?;
        *self.0.clock.borrow_mut() = Some(Clock {
            drawing,
            holder,
            cx: Rc::clone(cx),
            at,
            width,
            depth,
            outer_left,
            x,
            shown: super::clock::settings(),
            _glass: glass,
        });
        Ok(())
    }

    /// The weather where the bar has it (see the module): the bar `bar_w`
    /// wide from `inset`, at `bar_y`, its apps' row `row`.
    fn draw_weather(
        &self,
        cx: &Rc<Context>,
        layout: &Layout,
        m: &Metrics,
        (inset, bar_y, bar_w): (f32, f32, f32),
        row: (f32, f32),
        rtl: bool,
    ) -> Result<()> {
        *self.0.weather.borrow_mut() = None;
        let zones = layout
            .zones(super::bar_apps::start_aligned())
            .with_clock(super::clock::at())
            .with_weather(super::weather::shown());
        let Some((zone, i)) = zones.find(Element::Weather) else {
            return Ok(());
        };
        let depth = m.depth;
        let width = super::weather::width(cx, depth);
        let (start, end) = layout.room_in(&zones, zone, depth, m.plate);
        // The clock beside it, between it and the zone's end.
        let clock = self.0.clock.borrow().as_ref().map_or(0.0, |c| c.width);
        let all = zones.zone(zone);
        let clock_before = all[..i].contains(&Element::Clock);
        let clock_after = all[i + 1..].contains(&Element::Clock);
        let start = start + if clock_before { clock } else { 0.0 };
        let end = end + if clock_after { clock } else { 0.0 };
        let before_apps = zones
            .zone(Zone::Centre)
            .iter()
            .position(|&e| e == Element::Apps)
            .is_some_and(|apps| i < apps);
        let x = match (zone, rtl) {
            (Zone::Leading, false) => inset + start,
            (Zone::Leading, true) => inset + bar_w - start - width,
            (Zone::Trailing, false) => inset + bar_w - end - width,
            (Zone::Trailing, true) => inset + end,
            (Zone::Centre, false) if before_apps => row.0 - width,
            (Zone::Centre, true) if before_apps => row.1,
            (Zone::Centre, false) => row.1,
            (Zone::Centre, true) => row.0 - width,
        };
        let holder = cx.ui.compositor().CreateContainerVisual()?;
        holder.SetOffset(Vector3 {
            X: x,
            Y: bar_y,
            Z: 0.0,
        })?;
        if super::weather::faded() {
            holder.SetOpacity(super::weather::FADED)?;
        }
        self.0.bar.Children()?.InsertAtTop(&holder)?;
        let paint_cx = Rc::clone(cx);
        let own = self.0.own.clone();
        let text = vanta_ui::widgets::Drawing::new(
            cx,
            &holder,
            (width, depth),
            Box::new(move |dc, size| {
                as_own(own.as_deref(), || {
                    super::weather::paint(&paint_cx, dc, size.Height)
                })
            }),
        )?;
        let picture = match super::weather::picture_at(cx, depth) {
            Some((px, py, size)) => {
                let paint_cx = Rc::clone(cx);
                let own = self.0.own.clone();
                let d = vanta_ui::widgets::Drawing::new(
                    cx,
                    &holder,
                    (size, size),
                    Box::new(move |dc, s| {
                        as_own(own.as_deref(), || {
                            super::weather::paint_picture(&paint_cx, dc, s.Width)
                        })
                    }),
                )?;
                d.visual().SetOffset(Vector3 {
                    X: px,
                    Y: py,
                    Z: 0.0,
                })?;
                Some(d)
            }
            None => None,
        };
        let glass = super::weather::glass(cx, &holder, depth, Backdrop::Window)?;
        *self.0.weather.borrow_mut() = Some(Weather {
            _text: text,
            _picture: picture,
            _glass: glass,
            x,
            width,
        });
        Ok(())
    }

    /// How wide what the bar's centre holds before its apps is, and after
    /// them, in reading order: the clock and the weather.
    fn beside(&self, cx: &Rc<Context>, layout: &Layout, depth: f32) -> (f32, f32) {
        let zones = layout
            .zones(super::bar_apps::start_aligned())
            .with_clock(super::clock::at())
            .with_weather(super::weather::shown());
        let centre = zones.zone(Zone::Centre);
        let apps = centre.iter().position(|&e| e == Element::Apps);
        let mut sides = (0.0, 0.0);
        for (i, e) in centre.iter().enumerate() {
            let width = match e {
                Element::Clock => super::clock::width(cx, depth),
                Element::Weather => super::weather::width(cx, depth),
                _ => continue,
            };
            if apps.is_some_and(|apps| i < apps) {
                sides.0 += width;
            } else {
                sides.1 += width;
            }
        }
        sides
    }

    /// The islands at the bar's ends (it is `bar.1` wide from `bar.0`):
    /// round the clock and the weather that are not beside the apps' `row`,
    /// from the bar's end to `room` past them.
    fn at_ends(&self, bar: (f32, f32), row: (f32, f32), room: f32) -> Vec<(f32, f32)> {
        let clock = self.0.clock.borrow().as_ref().map(|c| (c.x, c.width));
        let weather = self.0.weather.borrow().as_ref().map(|w| (w.x, w.width));
        let shown = [clock, weather];
        let beside = |x: f32, w: f32| (x + w - row.0).abs() < 1.0 || (x - row.1).abs() < 1.0;
        let ends = || shown.iter().flatten().filter(|(x, w)| !beside(*x, *w));
        let left = ends()
            .filter(|(x, _)| *x < row.0)
            .map(|(x, w)| x + w)
            .reduce(f32::max);
        let right = ends()
            .filter(|(x, _)| *x > row.0)
            .map(|(x, _)| *x)
            .reduce(f32::min);
        let left = left.map(|end| (0.0, end + room - bar.0));
        let right = right.map(|start| {
            let x = start - room - bar.0;
            (x, bar.1 - x)
        });
        left.into_iter().chain(right).collect()
    }

    /// It shows `look` laid out as `layout` from now on.
    pub fn show(&self, look: BarLook, layout: Layout) -> Result<()> {
        *self.0.shows.borrow_mut() = (look.clamped(), layout);
        self.draw()
    }

    /// Draws the bar again as it shows it.
    fn draw(&self) -> Result<()> {
        let own = self.0.own.clone();
        as_own(own.as_deref(), || self.draw_as_shown())
    }

    fn draw_as_shown(&self) -> Result<()> {
        let me = &self.0;
        let (w, h) = me.stage.size();
        if w <= 0.0 || h <= 0.0 {
            return Ok(());
        }
        let (look, layout) = me.shows.borrow().clone();
        // The bar in the mode its look reads in and the way it runs, as the
        // bars are.
        let page = &me.cx;
        let theme = bar_parts::theme(&look, page.theme, None);
        let direction = layout.way.direction();
        let cx = &if theme == page.theme && direction == page.direction {
            Rc::clone(page)
        } else {
            let mut own = Context::new(&page.ui, theme, direction, page.scale)?;
            own.set_reading(page.reading());
            if let Some(own) = Rc::get_mut(&mut own) {
                own.accent = page.accent;
            }
            own
        };
        *me.bar_cx.borrow_mut() = Some(Rc::clone(cx));
        let c = cx.ui.compositor();
        me.bar.Children()?.RemoveAll()?;
        let mut kept = Vec::new();
        let k = scale(w);
        me.bar.SetScale(Vector3 { X: k, Y: k, Z: 1.0 })?;
        let (screen_w, screen_h) = (w / k, h / k);
        let m = Metrics::of(&look);
        let inset = layout.inset();
        let corner = layout.corner(m.depth);
        let (bar_w, depth) = (screen_w - 2.0 * inset, m.depth);
        let bar_y = if layout.top {
            inset
        } else {
            screen_h - inset - depth
        };

        let rtl = cx.rtl();
        let reveal = REVEAL as f32 / cx.scale;
        let away = if layout.top {
            reveal - (bar_y + depth) * k
        } else {
            h - reveal - bar_y * k
        };
        if bar_parts::line_shown(&look) && !layout.islands() {
            let line = c.CreateSpriteVisual()?;
            line.SetBrush(&c.CreateColorBrushWithColor(vanta_ui::surface::ui_color(
                LINE_SUBTLE.get(cx.theme),
            ))?)?;
            let px = 1.0 / (cx.scale * k);
            line.SetSize(Vector2 { X: bar_w, Y: px })?;
            let y = if layout.top {
                bar_y + depth - px
            } else {
                bar_y
            };
            line.SetOffset(Vector3 {
                X: inset,
                Y: y,
                Z: 0.0,
            })?;
            me.bar.Children()?.InsertAtTop(&line)?;
        }

        // The apps, centred as Windows 11 centres them, each as wide as
        // the bar's own: the slot, and its name when the look shows it.
        let corners = bar_parts::plate_radius(&look, m.plate);
        let named = |i: usize| match look.labels {
            Labels::Never => false,
            Labels::Active => APPS[i].1,
            Labels::Always => true,
        };
        let from = (m.slot + m.icon) / 2.0 + NAME_GAP;
        let widths: Vec<f32> = (0..APPS.len())
            .map(|i| named_width(&m, if named(i) { NAMES[i] } else { 0.0 }))
            .collect();
        let total: f32 = widths.iter().sum();
        let top = bar_y + (depth - m.plate) / 2.0;
        // An island is centred with all it holds.
        let (lead, trail) = if layout.islands() {
            self.beside(cx, &layout, depth)
        } else {
            (0.0, 0.0)
        };
        let mut along = (screen_w - total - lead - trail) / 2.0 + if rtl { trail } else { lead };
        self.0.rest.set(Rest {
            k,
            strip: (bar_y * k, (bar_y + depth) * k),
            away,
            row: (along, along + total),
        });
        let mut moving = Vec::new();
        let order: Vec<usize> = if rtl {
            (0..APPS.len()).rev().collect()
        } else {
            (0..APPS.len()).collect()
        };
        for i in order {
            let (windows, front) = APPS[i];
            let width = widths[i];
            let wide = width - (m.slot - m.plate);
            let x = along + (m.slot - m.plate) / 2.0;
            along += width;
            // Along the app from its start: right to left from its right.
            let at = |x: f32, w: f32| if rtl { wide - x - w } else { x };
            let app = c.CreateContainerVisual()?;
            app.SetOffset(Vector3 {
                X: x,
                Y: top,
                Z: 0.0,
            })?;
            app.SetSize(Vector2 {
                X: wide,
                Y: m.plate,
            })?;
            me.bar.Children()?.InsertAtTop(&app)?;
            let dress = c.CreateContainerVisual()?;
            app.Children()?.InsertAtTop(&dress)?;
            if let Some(glass) =
                bar_parts::dress_plate(cx, &dress, &look, (wide, m.plate), Backdrop::Window)?
            {
                kept.push(glass);
            }
            let running = windows > 0;
            if front && look.highlight {
                let raised = cx.sprite(
                    &app,
                    &cx.plate(bar_parts::raised(cx, corners), false)?,
                    (wide, m.plate),
                )?;
                raised.SetIsVisible(true)?;
            }
            let colour = bar_parts::mark_colour(cx, &look, front);
            if running && look.mark == Mark::Glow {
                let glow = c.CreateSpriteVisual()?;
                glow.SetBrush(&bar_parts::glow(cx, &look, front)?)?;
                glow.SetSize(Vector2 {
                    X: m.plate,
                    Y: m.plate,
                })?;
                glow.SetOffset(Vector3 {
                    X: at(0.0, m.plate),
                    Y: 0.0,
                    Z: 0.0,
                })?;
                app.Children()?.InsertAtTop(&glow)?;
            }
            // A picture of an icon: a tile of `text.secondary`, the one in
            // front the accent.
            let tint = if front {
                cx.accent
            } else {
                TEXT_SECONDARY.get(cx.theme)
            };
            let icon = Look::new(m.icon * ICON_CORNERS, tint, None).flat();
            let tile = cx.sprite(&app, &cx.plate(icon, false)?, (m.icon, m.icon))?;
            let off = (m.plate - m.icon) / 2.0;
            tile.SetOffset(Vector3 {
                X: at(off, m.icon),
                Y: off,
                Z: 0.0,
            })?;
            // It grows from its middle, as the bars' icons do.
            tile.SetCenterPoint(Vector3 {
                X: m.icon / 2.0,
                Y: m.icon / 2.0,
                Z: 0.0,
            })?;
            moving.push(Moving {
                app: Animated::new(cx.motion(), &app.cast()?)?,
                icon: Animated::new(cx.motion(), &tile.cast()?)?,
                at: (x, top),
                centre: x + at(off, m.icon) + m.icon / 2.0,
            });
            if named(i) {
                let room = (width - from - NAME_END).max(0.0);
                let line = Look::new(NAME_LINE / 2.0, TEXT_SECONDARY.get(cx.theme), None).flat();
                let name = cx.sprite(&app, &cx.plate(line, false)?, (room, NAME_LINE))?;
                let inset = (m.slot - m.plate) / 2.0;
                name.SetOffset(Vector3 {
                    X: at(from - inset, room),
                    Y: (m.plate - NAME_LINE) / 2.0,
                    Z: 0.0,
                })?;
            }
            if running && !matches!(look.mark, Mark::Glow | Mark::Hidden) {
                let (mw, mh) = bar_parts::mark_size(&look, front);
                let pill = Look::new(mh / 2.0, colour, None).flat();
                let mark = cx.sprite(&app, &cx.plate(pill, false)?, (mw, mh))?;
                let px = 1.0 / (cx.scale * k);
                let edge_side = layout.top == (look.mark_side == MarkSide::Inner);
                let y = if edge_side { m.plate - px - mh } else { px };
                mark.SetOffset(Vector3 {
                    X: at((m.plate - mw) / 2.0, mw),
                    Y: y,
                    Z: 0.0,
                })?;
            }
        }
        let row = self.0.rest.get().row;
        self.draw_clock(cx, &layout, &m, (inset, bar_y, bar_w), screen_w, row, rtl)?;
        self.draw_weather(cx, &layout, &m, (inset, bar_y, bar_w), row, rtl)?;
        // What the bar is laid on, under it all: the bars' own plates, on
        // the stage's drawing in place of the desktop.
        let glass = if layout.islands() {
            let (left, right) = if rtl { (trail, lead) } else { (lead, trail) };
            let room = layout.end_room(depth, m.plate);
            let mut islands = vec![(
                row.0 - left - room - inset,
                row.1 - row.0 + left + right + 2.0 * room,
            )];
            islands.extend(self.at_ends((inset, bar_w), row, room));
            islands
                .into_iter()
                .map(|r| layout.island(r, bar_w, depth))
                .collect()
        } else {
            vec![(0.0, 0.0, bar_w, depth)]
        };
        for (x, y, w, h) in glass {
            let plate = GlassPlate::new(
                &cx.ui,
                bar_parts::material(&look),
                Backdrop::Window,
                corner,
                cx.theme,
                cx.scale * k,
            )?;
            plate.set_size(&cx.ui, w, h)?;
            plate.show_edge(&cx.ui, look.outline)?;
            plate.show_glass(&cx.ui, bar_parts::glass_shown(&look))?;
            plate.show_shadow(bar_parts::shadow_shown(&look, layout.islands()))?;
            plate.set_layers(&cx.ui, &bar_parts::layers(&cx.ui, &look, rtl)?)?;
            plate.visual().SetOffset(Vector3 {
                X: inset + x,
                Y: bar_y + y,
                Z: 0.0,
            })?;
            me.bar.Children()?.InsertAtBottom(plate.visual())?;
            kept.push(plate);
        }
        // The island at rest, on the desktop under the bar.
        me.desk.Children()?.RemoveAll()?;
        me.desk.SetScale(Vector3 { X: k, Y: k, Z: 1.0 })?;
        me.desk.SetSize(Vector2 {
            X: screen_w,
            Y: screen_h,
        })?;
        let saved;
        let s = match me.own.as_deref() {
            Some(s) => s,
            None => {
                saved = vanta_core::paths::data_dir()
                    .map(|dir| vanta_core::settings::load_settings(&dir))
                    .unwrap_or_default();
                &saved
            }
        };
        *me.plate.borrow_mut() =
            super::overlay::staged(&cx.ui, &me.desk, (screen_w, screen_h), cx.scale * k, s)?;
        *me.kept.borrow_mut() = kept;
        *me.apps.borrow_mut() = moving;
        self.settle()?;
        self.magnify()
    }

    /// The pointer is at `p` over the stage, or left it.
    fn pointer(&self, p: Option<(f32, f32)>) -> Result<()> {
        let me = &self.0;
        me.pointer.set(p);
        if me.shows.borrow().0.hide == Hide::Always {
            if self.over_bar() {
                self.slide(false, true)?;
            } else if !me.hidden.get() {
                self.wait();
            }
        }
        self.magnify()
    }

    /// Whether the pointer is where the bar rests.
    fn over_bar(&self) -> bool {
        let (top, foot) = self.0.rest.get().strip;
        self.0
            .pointer
            .get()
            .is_some_and(|(_, y)| y >= top && y <= foot)
    }

    fn wants_hidden(&self) -> bool {
        self.0.shows.borrow().0.hide == Hide::Always && !self.over_bar()
    }

    /// After a new look: hidden or shown as it says, a bar that has just
    /// been told to hide leaving [`DELAY`] later as the bars do.
    fn settle(&self) -> Result<()> {
        let me = &self.0;
        let first = me.first.replace(false);
        if !self.wants_hidden() {
            return self.slide(false, !first);
        }
        if first || me.hidden.get() {
            // Where it hides may have moved with the look.
            return self.slide(true, false);
        }
        self.wait();
        Ok(())
    }

    /// Hides it after [`DELAY`], if it still should then.
    fn wait(&self) {
        let me = &self.0;
        let n = me.waiting.get() + 1;
        me.waiting.set(n);
        let weak = Rc::downgrade(&self.0);
        let armed = me.cx.ui.after(DELAY, move || {
            let Some(me) = weak.upgrade() else {
                return;
            };
            if me.waiting.get() != n {
                return;
            }
            let me = Preview(me);
            if me.wants_hidden() {
                if let Err(e) = me.slide(true, true) {
                    crate::log::error("bar preview", &e);
                }
            }
        });
        if let Err(e) = armed {
            crate::log::error("bar preview", &e);
        }
    }

    /// Slides the bar away (`hidden`) or back, with the bars' spring when
    /// `animate` and it changes.
    fn slide(&self, hidden: bool, animate: bool) -> Result<()> {
        let me = &self.0;
        if !hidden {
            // A wait under way no longer hides it.
            me.waiting.set(me.waiting.get() + 1);
        }
        let changed = me.hidden.replace(hidden) != hidden;
        let y = if hidden { me.rest.get().away } else { 0.0 };
        let spring = (animate && changed).then_some(super::bar_hide::SPRING);
        me.slide.offset(
            Vector3 {
                X: 0.0,
                Y: y,
                Z: 0.0,
            },
            spring,
        )?;
        if changed {
            self.magnify()?;
        }
        Ok(())
    }

    /// The apps magnified round the pointer while it is over the bar and
    /// the look magnifies, or at rest.
    fn magnify(&self) -> Result<()> {
        let me = &self.0;
        let band = Band::of(&me.shows.borrow().0);
        let rest = me.rest.get();
        let cursor = me
            .pointer
            .get()
            .filter(|_| !me.hidden.get() && self.over_bar())
            .map(|(x, _)| x / rest.k);
        let apps = me.apps.borrow();
        let centres: Vec<f32> = apps.iter().map(|a| a.centre).collect();
        let placed = match (band, cursor) {
            (Some(band), Some(cursor)) => bar_magnify::magnify(&centres, cursor, 1.0, &band),
            _ => centres.iter().map(|&c| (c, 1.0)).collect(),
        };
        let spring = Some(bar_magnify::SPRING);
        let mut scales = Vec::with_capacity(apps.len());
        for (a, (centre, scale)) in apps.iter().zip(placed) {
            a.app.offset(
                Vector3 {
                    X: a.at.0 + centre - a.centre,
                    Y: a.at.1,
                    Z: 0.0,
                },
                spring,
            )?;
            a.icon.scale(
                Vector3 {
                    X: scale,
                    Y: scale,
                    Z: 1.0,
                },
                spring,
            )?;
            scales.push(scale);
        }
        *me.scales.borrow_mut() = scales;
        Ok(())
    }
}

/// The small desktop, drawn as the Gallery's preview draws a frame of a
/// game: a sky sweeping from the accent at its top left into `bg.inset`,
/// two ranges of hills against it: something for the glass to show.
fn desktop(dc: &ID2D1DeviceContext, size: Size, theme: Theme, accent: Color) -> Result<()> {
    let (w, h) = (size.w, size.h);
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: d2d(accent),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: d2d(BG_INSET.get(theme)),
        },
    ];
    let hill = |x: f32, y: f32, rx: f32, ry: f32| D2D1_ELLIPSE {
        point: Vector2 { X: x * w, Y: y * h },
        radiusX: rx * w,
        radiusY: ry * h,
    };
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    unsafe {
        let collection =
            (**dc).CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let sky = dc.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: 0.0, Y: 0.0 },
                endPoint: Vector2 { X: w * 0.6, Y: h },
            },
            None,
            &collection,
        )?;
        dc.FillRectangle(&rect(0.0, 0.0, w, h), &sky);
        let far = dc.CreateSolidColorBrush(&d2d(accent.with_alpha(0.3)), None)?;
        dc.FillEllipse(&hill(0.78, 1.02, 0.42, 0.42), &far);
        dc.FillEllipse(&hill(0.18, 1.08, 0.36, 0.38), &far);
        let near = dc.CreateSolidColorBrush(&d2d(BG_RAISED.get(theme)), None)?;
        dc.FillEllipse(&hill(0.42, 1.24, 0.62, 0.42), &near);
    }
    Ok(())
}
