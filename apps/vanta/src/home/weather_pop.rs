//! The weather's popover (`04` S3; Muelle's `apps/dock/src/weather/`): a
//! click on the weather opens it over the element in its middle, as the
//! bar's menus (`bar_menu`): Frosted glass, 400 DIP wide (Muelle's), in a
//! hidden window of its own that takes the foreground, so a press
//! elsewhere, Escape or a second click closes it.
//!
//! It shows the place and when it was read; now (the picture, the
//! temperature, the condition, what it feels like, the chance of rain
//! this hour: Muelle's); "Next hours", 12 of them in two pages of six
//! (Muelle's: 60 DIP a column, a button to each page at the heading's
//! end), each the hour, the picture, the temperature; "Next days", 7 (the
//! day, the picture, the low and the high on one scale for the week);
//! today's sunrise and sunset, in the place's own time; and at its foot
//! "Weather data by Open-Meteo.com", a link to it, as the forecast's terms
//! ask beside its data. While it is open it is drawn again when the
//! forecast changes.
//!
//! `#![allow(unsafe_code)]`: Direct2D's shapes.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use vanta_core::weather::{self as model, Forecast};
use vanta_ui::glass::{Kind as GlassKind, Material};
use vanta_ui::icon::Icon;
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{
    Align, Axis, Direction, Insets, Justify, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree,
};
use vanta_ui::scene::Scene;
use vanta_ui::surface::d2d;
use vanta_ui::text::{Para, Style};
use vanta_ui::tokens::icon;
use vanta_ui::tokens::{
    radius, space, Color, Theme, LINE_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY,
};
use vanta_ui::ui::Ui;
use vanta_ui::view::{Build, View};
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::layer::{Modality, Place, Popup, Style as PopupStyle};
use vanta_ui::widgets::{Access, Base, Context, Drawing, Role, Widget};
use vanta_ui::window::{give_foreground_back, Window, WindowOptions};
use windows::core::Result;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ROUNDED_RECT};

use super::weather;
use super::weather_icons;
use crate::i18n::tr;

/// Its width (Muelle's), and the room inside its edges (`02` §9: a
/// card's): six of Muelle's 60-DIP hour columns fill it.
const WIDTH: f32 = 400.0;
const PAD: f32 = space::SCALE[5];
/// The pictures: now, an hour's and a day's.
const NOW_PICTURE: f32 = 48.0;
const SMALL_PICTURE: f32 = 20.0;
/// The hours a page shows, and the buttons that turn it.
const PAGE: usize = 6;
const PAGE_BUTTON: f32 = 32.0;
/// How far the buttons reach past the edge, so the last chevron ends on
/// it as the lines' ends do: the icon's room in its button and the
/// chevron's in its 24-unit box (it ends at 15).
const OVERHANG: f32 = (PAGE_BUTTON - icon::BOX) / 2.0 + icon::BOX * 9.0 / 24.0;
/// One rule between the parts: a hairline, this far from what is above
/// and below it.
const AROUND_LINE: f32 = space::SCALE[4];
/// Where each part starts, from the top: now (the temperature's line and
/// the condition's), each list's heading (a row as tall as the buttons,
/// with or without them) and rows, the sun's line.
const NOW_TOP: f32 = 32.0;
const NOW_TALL: f32 = 54.0;
const HOURS_HEAD: f32 = NOW_TOP + NOW_TALL + 2.0 * AROUND_LINE;
const HOURS_TOP: f32 = HOURS_HEAD + PAGE_BUTTON + space::SCALE[1];
/// An hour: its time, its picture, its temperature.
const HOURS_TALL: f32 = 58.0;
const DAYS_HEAD: f32 = HOURS_TOP + HOURS_TALL + 2.0 * AROUND_LINE;
const DAYS_TOP: f32 = DAYS_HEAD + PAGE_BUTTON;
const DAY_ROW: f32 = 28.0;
const SUN_TOP: f32 = DAYS_TOP + DAY_ROW * model::DAYS as f32 + 2.0 * AROUND_LINE;
/// What it holds: the forecast, then the line with the link; with no
/// reading, the place and two lines.
const BODY: f32 = SUN_TOP + 20.0;
const EMPTY: f32 = NOW_TOP + 44.0;
const LINK: f32 = space::SCALE[6];
/// The day's name, its picture, its low, the scale, its high.
const DAY_NAME: f32 = 96.0;
const DAY_LOW: f32 = 36.0;
const DAY_TRACK: f32 = 4.0;

thread_local! {
    static HOST: RefCell<Option<Rc<Host>>> = RefCell::default();
}

/// The hidden window the popover opens from.
struct Host {
    window: Window,
    view: View,
    panel: Rc<RefCell<Option<Panel>>>,
}

impl Host {
    fn new(ui: &Rc<Ui>, theme: Theme, direction: Direction) -> Result<Self> {
        let window = Window::new(
            ui,
            &WindowOptions {
                title: "VANTA",
                size: (1.0, 1.0),
                quiet: true,
                hidden: true,
                theme,
                ..WindowOptions::default()
            },
        )?;
        let slot: Rc<RefCell<Option<Panel>>> = Rc::default();
        let build: Build = {
            let slot = Rc::clone(&slot);
            Rc::new(move |b| {
                let layer = b.layer().clone();
                let cx = Rc::clone(b.cx());
                let panel = Panel::new(&cx, &layer, b.tree())?;
                b.floating(panel.clone());
                *slot.borrow_mut() = Some(panel);
                Ok(())
            })
        };
        let view = View::new(ui, &window, theme, direction, super::menu::words(), build)?;
        Ok(Self {
            window,
            view,
            panel: slot,
        })
    }

    fn panel(&self) -> Option<Panel> {
        self.panel.borrow().clone()
    }

    fn is_open(&self) -> bool {
        self.panel().is_some_and(|p| p.0.popup.is_open())
    }

    /// Opens it over `button` on the screen (physical pixels, as the bar's
    /// menus take it).
    fn open(&self, button: RECT, theme: Theme, direction: Direction) -> Result<()> {
        self.window.move_to(button.left, button.top);
        self.view.restyle(theme, direction, super::menu::words())?;
        self.window.take_foreground();
        let (Some(a), Some(b)) = (
            self.window.from_screen(button.left, button.top),
            self.window.from_screen(button.right, button.bottom),
        ) else {
            return Ok(());
        };
        let gap = vanta_ui::widgets::layer::GAP;
        let h = (b.1 - a.1 - gap).max(0.0);
        let r = if super::bar::at_top() {
            Rect::new(a.0, a.1, b.0 - a.0, h)
        } else {
            Rect::new(a.0, a.1 + gap, b.0 - a.0, h)
        };
        if let Some(panel) = self.panel() {
            panel.fit();
            panel.turn(0)?;
            panel
                .0
                .popup
                .open(&self.window, Place::Centred(r), None, true);
            panel.listen();
        }
        Ok(())
    }

    fn close(&self) {
        if let Some(panel) = self.panel() {
            if let Err(e) = panel.0.popup.close() {
                crate::log::error("weather", &e);
            }
        }
    }
}

/// Opens the popover over the weather at `frame` on `bar`, or closes it
/// when it is open.
pub fn toggle(bar: &Window, frame: Rect) {
    toggle_in(bar, frame, super::bar::system_theme());
}

/// [`toggle`] in `theme` (the gate's pictures show both modes).
pub fn toggle_in(bar: &Window, frame: Rect, theme: Theme) {
    let direction = super::direction();
    let Some(ui) = Ui::current() else {
        return;
    };
    let kept = HOST.with(|h| h.borrow().clone());
    // Making its window lets messages in: nothing is held meanwhile.
    let host = kept.or_else(|| match Host::new(&ui, theme, direction) {
        Ok(made) => {
            let made = Rc::new(made);
            HOST.with(|h| *h.borrow_mut() = Some(Rc::clone(&made)));
            Some(made)
        }
        Err(e) => {
            crate::log::error("weather", &e);
            None
        }
    });
    let Some(host) = host else {
        return;
    };
    if host.is_open() {
        host.close();
        return;
    }
    let Some((x, y)) = bar.position() else {
        return;
    };
    let s = bar.scale();
    let height = bar.size().1;
    let px = |dips: f32| (dips * s).round() as i32;
    // Its column, from `ABOVE_BAR` past the bar's inner side to its edge,
    // as the bar's menus.
    let past = px(super::bar_menu::ABOVE_BAR);
    let top = super::bar::at_top();
    let button = RECT {
        left: x + px(frame.x),
        top: if top { y } else { y - past },
        right: x + px(frame.x + frame.w),
        bottom: y + px(height) + if top { past } else { 0 },
    };
    if let Err(e) = host.open(button, theme, direction) {
        crate::log::error("weather", &e);
    }
}

/// The popover's own window while it is open (tests).
pub fn popup_window() -> Option<vanta_ui::popup::PopupWindow> {
    HOST.with(|h| {
        h.borrow()
            .as_ref()
            .and_then(|h| h.panel())
            .and_then(|p| p.0.popup.window())
    })
}

/// Whether the popover is open.
pub fn is_open() -> bool {
    HOST.with(|h| h.borrow().as_ref().is_some_and(|h| h.is_open()))
}

/// The bars went: the popover goes with them.
pub fn end() {
    if let Some(h) = HOST.with(|h| h.borrow_mut().take()) {
        h.close();
    }
}

/// The popover itself: a Frosted popup holding the forecast and the link.
#[derive(Clone)]
struct Panel(Rc<PanelInner>);

struct PanelInner {
    cx: Rc<Context>,
    popup: Popup,
    body: Base,
    link: Base,
    /// The hours' page shown, and the buttons to the other.
    page: Rc<Cell<usize>>,
    earlier: Button,
    later: Button,
    /// The body's leaf, the buttons' holder and what holds it, the room
    /// inside: with no reading the body is short and has no buttons.
    nodes: (NodeId, NodeId, NodeId, f32),
    short: Cell<bool>,
    /// The pointer is on the link.
    over_link: Rc<Cell<bool>>,
    drawings: RefCell<Vec<Drawing>>,
    /// Its listener while it is open.
    heard: Cell<Option<u64>>,
}

impl Panel {
    fn new(
        cx: &Rc<Context>,
        layer: &vanta_ui::widgets::layer::Layer,
        tree: &mut Tree,
    ) -> Result<Self> {
        let inner = WIDTH - 2.0 * PAD;
        let column = tree.add(
            Kind::Stack(Stack {
                axis: Axis::Vertical,
                gap: 0.0,
                justify: Justify::Start,
                align: Align::Start,
                wrap: false,
                line_gap: 0.0,
            }),
            Props::default(),
        );
        let body = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(inner, BODY))),
            Props::default(),
        );
        let link = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(inner, LINK))),
            Props::default(),
        );
        // The page buttons over the body, at the end of the hours' heading.
        let over = tree.add(Kind::Overlay, Props::default());
        let buttons = tree.add(
            Kind::Padding(Insets {
                start: 0.0,
                top: HOURS_HEAD,
                end: -OVERHANG,
                bottom: 0.0,
            }),
            Props {
                align: Some((Align::End, Align::Start)),
                ..Props::default()
            },
        );
        let row = tree.add(
            Kind::Stack(Stack::row().gap(space::SCALE[1])),
            Props::default(),
        );
        let earlier = IconButton::new(
            cx,
            tree,
            Icon::ChevronLeft,
            tr("Earlier hours"),
            Variant::Ghost,
        )?;
        let later = IconButton::new(
            cx,
            tree,
            Icon::ChevronRight,
            tr("Later hours"),
            Variant::Ghost,
        )?;
        tree.append(row, earlier.node());
        tree.append(row, later.node());
        tree.append(buttons, row);
        tree.append(over, body);
        tree.append(over, buttons);
        tree.append(column, over);
        tree.append(column, link);
        let popup = Popup::new(
            cx,
            layer,
            tree,
            column,
            PopupStyle {
                pad: Insets::all(PAD),
                modality: Modality::Light,
                scrim: false,
                material: Material::new(GlassKind::Frosted),
                radius: radius::LG,
                apart: true,
            },
        )?;
        let panel = Panel(Rc::new(PanelInner {
            cx: Rc::clone(cx),
            popup,
            body: Base::new(cx, body, 0.0)?,
            link: Base::new(cx, link, radius::XS)?,
            page: Rc::default(),
            earlier,
            later,
            nodes: (body, buttons, over, inner),
            short: Cell::new(false),
            over_link: Rc::default(),
            drawings: RefCell::default(),
            heard: Cell::new(None),
        }));
        for (button, to) in [(&panel.0.earlier, 0), (&panel.0.later, 1)] {
            let weak = Rc::downgrade(&panel.0);
            button.on_invoke(move || {
                if let Some(me) = weak.upgrade() {
                    if let Err(e) = Panel(me).turn(to) {
                        crate::log::error("weather", &e);
                    }
                }
            });
        }
        let weak = Rc::downgrade(&panel.0);
        panel.0.popup.on_close(move || {
            give_foreground_back();
            if let Some(me) = weak.upgrade() {
                if let Some(id) = me.heard.take() {
                    weather::forget(id);
                }
            }
        });
        Ok(panel)
    }

    /// The body as tall as what it shows: short, without the page buttons,
    /// while there is no reading.
    fn fit(&self) {
        let me = &self.0;
        let short = weather::reading().is_none();
        if short == me.short.replace(short) {
            return;
        }
        let (body, buttons, over, inner) = me.nodes;
        me.cx.change_tree(move |tree| {
            let tall = if short { EMPTY } else { BODY };
            tree.set_kind(body, Kind::Leaf(Leaf::Fixed(Size::new(inner, tall))));
            if short {
                tree.detach(buttons);
            } else {
                tree.append(over, buttons);
            }
        });
    }

    /// Shows the hours' page `to`: the body drawn again, the button to it
    /// off.
    fn turn(&self, to: usize) -> Result<()> {
        let me = &self.0;
        me.page.set(to);
        me.earlier.set_enabled(to > 0)?;
        me.later.set_enabled(to == 0)?;
        if let Some(body) = me.drawings.borrow().first() {
            body.repaint()?;
        }
        Ok(())
    }

    /// Drawn again while it is open, when the weather changes.
    fn listen(&self) {
        if self.0.heard.get().is_some() {
            return;
        }
        let weak = Rc::downgrade(&self.0);
        let id = weather::listen(move || {
            let Some(me) = weak.upgrade() else {
                return false;
            };
            Panel(Rc::clone(&me)).fit();
            for d in me.drawings.borrow().iter() {
                if let Err(e) = d.repaint() {
                    crate::log::error("weather", &e);
                }
            }
            me.popup.is_open()
        });
        self.0.heard.set(Some(id));
    }
}

impl Widget for Panel {
    fn node(&self) -> NodeId {
        self.0.popup.surface()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        me.popup.show(tree, scene)?;
        me.body.show(tree, scene)?;
        me.link.show(tree, scene)?;
        me.earlier.show(tree, scene)?;
        me.later.show(tree, scene)?;
        let body_cx = Rc::clone(&me.cx);
        let page = Rc::clone(&me.page);
        let body = Drawing::new(
            &me.cx,
            &me.body.root,
            me.body.size(),
            Box::new(move |dc, size| paint_body(&body_cx, dc, size.Width, page.get())),
        )?;
        let link_cx = Rc::clone(&me.cx);
        let over = Rc::clone(&me.over_link);
        let link = Drawing::new(
            &me.cx,
            &me.link.root,
            me.link.size(),
            Box::new(move |dc, size| paint_link(&link_cx, dc, size.Width, size.Height, over.get())),
        )?;
        *me.drawings.borrow_mut() = vec![body, link];
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.popup.place(tree)?;
        me.body.place(tree)?;
        me.link.place(tree)?;
        me.earlier.place(tree)?;
        me.later.place(tree)?;
        // The body's drawing follows its height (`fit`).
        if let Some(body) = me.drawings.borrow().first() {
            body.resize(&me.cx, me.body.size())?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        if !me.popup.is_open() {
            return;
        }
        me.popup.interactive(map);
        if !me.short.get() {
            me.earlier.interactive(map);
            me.later.interactive(map);
        }
        map.insert(me.link.node, me.link.interactive());
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.popup.is_open() {
            return Ok(false);
        }
        if me.popup.input(event)? {
            return Ok(true);
        }
        if !me.short.get() && (me.earlier.input(window, event)? || me.later.input(window, event)?) {
            return Ok(true);
        }
        let over = &me.over_link;
        let drawings = &me.drawings;
        let link = me.link.pointer(event, |on| {
            over.set(on);
            match drawings.borrow().get(1) {
                Some(d) => d.repaint(),
                None => Ok(()),
            }
        })?;
        if link {
            return Ok(true);
        }
        if let Event::Invoke(n, _) = *event {
            if n == me.link.node {
                crate::report::open(model::ATTRIBUTION_URL);
                me.popup.close()?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        if !me.popup.is_open() {
            return;
        }
        if !me.short.get() {
            me.earlier.access(out);
            me.later.access(out);
        }
        let mut link = Access::new(
            me.link.node,
            Role::Button,
            tr(model::ATTRIBUTION).to_owned(),
        );
        link.description = model::ATTRIBUTION_URL.to_owned();
        out.push(link);
    }
}

/// A rectangle, its corners rounded `r`, filled with `colour`.
fn rounded(
    dc: &ID2D1DeviceContext,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    colour: Color,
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

/// `s` kept left to right inside a line of either direction ("18°C" in an
/// Arabic line read as Windows' weather shows it, not "C°18"): a
/// left-to-right mark before its figures makes them, and what follows
/// them, left to right.
pub fn isolated(s: &str) -> String {
    format!("\u{200E}{s}\u{200E}")
}

/// The path `path` for a line of either direction: it reads from the drive
/// at the left to the file at the right, whatever its folders are called. It
/// is a left-to-right piece of its own, and a mark after every separator
/// keeps two Arabic names beside each other from changing places.
pub fn path_text(path: &std::path::Path) -> String {
    let path = path.display().to_string();
    let path = path.replace('\\', "\\\u{200E}");
    isolated(&format!("\u{202A}{path}\u{202C}"))
}

/// The temperature without its unit, as the lists show it.
fn degrees(celsius: f32) -> String {
    model::short_temperature(celsius, weather::fahrenheit())
}

/// The hour of `time` at the place, as the strip shows it.
fn hour_text(time: i64, offset: i32) -> String {
    let (h, _) = model::local_time(time, offset);
    if super::clock::settings().hour24(super::clock::windows_h24()) {
        format!("{h:02}")
    } else {
        let words = super::clock::words();
        let twelve = match h % 12 {
            0 => 12,
            h => h,
        };
        format!("{twelve} {}", if h < 12 { words.am } else { words.pm })
    }
}

/// Draws the forecast in a box `width` wide.
fn paint_body(cx: &Context, dc: &ID2D1DeviceContext, width: f32, page: usize) -> Result<()> {
    let rtl = cx.direction == Direction::Rtl;
    let light = cx.theme == Theme::Light;
    let (primary, secondary) = (cx.colour(TEXT_PRIMARY), cx.colour(TEXT_SECONDARY));
    let at = |start: f32, w: f32| if rtl { width - start - w } else { start };
    let lay = |s: &str, style: Style| {
        cx.text
            .layout(s, style, Para::new(cx.direction), f32::INFINITY)
    };
    let settings = weather::settings();
    let Some(place) = settings.place.as_ref() else {
        return Ok(());
    };
    // The place, and when it was read, on one baseline; a long name is cut
    // before the other.
    let head = |room: f32| -> Result<f32> {
        let words = weather::place_name(place);
        let name = lay(&words, Style::BODY_STRONG)?;
        if name.size().w <= room {
            name.draw(dc, at(0.0, name.size().w), 0.0, primary)?;
            return Ok(name.baseline());
        }
        let para = Para::new(cx.direction).single_line();
        let name = cx.text.layout(&words, Style::BODY_STRONG, para, room)?;
        name.draw(dc, at(0.0, room), 0.0, primary)?;
        Ok(name.baseline())
    };
    let Some(f) = weather::reading() else {
        head(width)?;
        let none = cx.text.layout(
            tr("No reading: VANTA is offline, or the service did not answer."),
            Style::BODY,
            Para::new(cx.direction),
            width,
        )?;
        // Wrapped to the width, the layout itself puts each line at its
        // start side.
        none.draw(dc, 0.0, NOW_TOP, secondary)?;
        return Ok(());
    };
    let read = lay(
        &format!("{} {}", tr("Read at"), weather::here(f.read)),
        Style::CAPTION,
    )?;
    let rs = read.size();
    let base = head(width - rs.w - space::SCALE[3])?;
    read.draw(
        dc,
        at(width - rs.w, rs.w),
        base - read.baseline(),
        secondary,
    )?;
    let now = weather::unix_now();
    paint_now(cx, dc, &f, now, width, &at)?;
    let line = cx.colour(LINE_SUBTLE);
    for y in [HOURS_HEAD, DAYS_HEAD, SUN_TOP] {
        rounded(dc, 0.0, y - AROUND_LINE, width, 1.0, 0.0, line)?;
    }
    // Each heading in the middle of its row.
    for (title, top) in [("Next hours", HOURS_HEAD), ("Next days", DAYS_HEAD)] {
        let t = lay(tr(title), Style::CAPTION)?;
        let y = top + (PAGE_BUTTON - t.size().h) / 2.0;
        t.draw(dc, at(0.0, t.size().w), y, secondary)?;
    }
    // The page's hours, a column each from the start side.
    let hours = f.next_hours(now);
    let column = width / PAGE as f32;
    for (i, h) in hours.iter().enumerate().skip(page * PAGE).take(PAGE) {
        let col = (i - page * PAGE) as f32;
        let centre = at(column * col, column) + column / 2.0;
        let label = if i == 0 {
            tr("Now").to_owned()
        } else {
            hour_text(h.time, f.offset)
        };
        let label = lay(&label, Style::MICRO)?;
        label.draw(dc, centre - label.size().w / 2.0, HOURS_TOP, secondary)?;
        // Now is what the reading says now, as at the top.
        let (celsius, condition, day) = if i == 0 {
            (f.now.celsius, f.now.condition, f.now.day)
        } else {
            (h.celsius, h.condition, h.day)
        };
        weather_icons::paint(
            dc,
            condition,
            day,
            light,
            (centre - SMALL_PICTURE / 2.0, HOURS_TOP + 18.0),
            SMALL_PICTURE,
        )?;
        let t = lay(&degrees(celsius), Style::CAPTION)?;
        t.draw(dc, centre - t.size().w / 2.0, HOURS_TOP + 42.0, primary)?;
    }
    // Seven days, the lows and highs on the week's scale.
    let days = f.next_days(now);
    let span = Forecast::span(days);
    let track_start = DAY_NAME + SMALL_PICTURE + 12.0 + DAY_LOW + 8.0;
    let track_end = width - DAY_LOW - 8.0;
    let words = super::clock::words();
    for (i, d) in days.iter().enumerate().take(model::DAYS) {
        let top = DAYS_TOP + DAY_ROW * i as f32;
        let middle = top + DAY_ROW / 2.0;
        let name = if i == 0 {
            tr("Today").to_owned()
        } else {
            words.weekdays[model::weekday(d.time, f.offset) as usize % 7].to_owned()
        };
        let name = lay(&name, Style::BODY)?;
        name.draw(
            dc,
            at(0.0, name.size().w),
            middle - name.size().h / 2.0,
            primary,
        )?;
        weather_icons::paint(
            dc,
            d.condition,
            true,
            light,
            (at(DAY_NAME, SMALL_PICTURE), middle - SMALL_PICTURE / 2.0),
            SMALL_PICTURE,
        )?;
        let low = lay(&degrees(d.low), Style::BODY)?;
        let start = DAY_NAME + SMALL_PICTURE + 12.0;
        // Each figure against the scale.
        let low_x = start + DAY_LOW - low.size().w;
        low.draw(
            dc,
            at(low_x, low.size().w),
            middle - low.size().h / 2.0,
            secondary,
        )?;
        let high = lay(&degrees(d.high), Style::BODY)?;
        let high_x = width - high.size().w;
        high.draw(
            dc,
            at(high_x, high.size().w),
            middle - high.size().h / 2.0,
            primary,
        )?;
        let track = track_end - track_start;
        rounded(
            dc,
            at(track_start, track),
            middle - DAY_TRACK / 2.0,
            track,
            DAY_TRACK,
            DAY_TRACK / 2.0,
            cx.colour(TEXT_TERTIARY).with_alpha(0.35),
        )?;
        if let Some((lo, hi)) = span {
            let range = (hi - lo).max(0.1);
            let from = track_start + track * (d.low - lo) / range;
            let to = track_start + track * (d.high - lo) / range;
            let w = (to - from).max(DAY_TRACK);
            rounded(
                dc,
                at(from, w),
                middle - DAY_TRACK / 2.0,
                w,
                DAY_TRACK,
                DAY_TRACK / 2.0,
                cx.accent,
            )?;
        }
    }
    // Today's sunrise and sunset, in the place's own time.
    if let Some(today) = days.first() {
        let sun = |time: Option<i64>| {
            time.map(|t| {
                let (h, m) = model::local_time(t, f.offset);
                weather::clock_text(h, m)
            })
        };
        if let Some(rise) = sun(today.sunrise) {
            let t = lay(&format!("{} {rise}", tr("Sunrise")), Style::CAPTION)?;
            t.draw(dc, at(0.0, t.size().w), SUN_TOP, secondary)?;
        }
        if let Some(set) = sun(today.sunset) {
            let t = lay(&format!("{} {set}", tr("Sunset")), Style::CAPTION)?;
            t.draw(dc, at(width - t.size().w, t.size().w), SUN_TOP, secondary)?;
        }
    }
    Ok(())
}

/// Now: the picture, the temperature and the condition at the start;
/// what it feels like and the chance of rain this hour at the end.
fn paint_now(
    cx: &Context,
    dc: &ID2D1DeviceContext,
    f: &Forecast,
    now: i64,
    width: f32,
    at: &dyn Fn(f32, f32) -> f32,
) -> Result<()> {
    let (primary, secondary) = (cx.colour(TEXT_PRIMARY), cx.colour(TEXT_SECONDARY));
    let lay = |s: &str, style: Style| {
        cx.text
            .layout(s, style, Para::new(cx.direction), f32::INFINITY)
    };
    let fahrenheit = weather::fahrenheit();
    // The picture in the middle of the two lines beside it.
    weather_icons::paint(
        dc,
        f.now.condition,
        f.now.day,
        cx.theme == Theme::Light,
        (
            at(0.0, NOW_PICTURE),
            NOW_TOP + (NOW_TALL - NOW_PICTURE) / 2.0,
        ),
        NOW_PICTURE,
    )?;
    let text_start = NOW_PICTURE + space::SCALE[3];
    let t = lay(
        &model::temperature(f.now.celsius, fahrenheit),
        Style::DISPLAY,
    )?;
    t.draw(dc, at(text_start, t.size().w), NOW_TOP, primary)?;
    let c = lay(tr(f.now.condition.words(f.now.day)), Style::BODY)?;
    let c_top = NOW_TOP + t.size().h;
    c.draw(dc, at(text_start, c.size().w), c_top, secondary)?;
    // At the end, each line on its partner's baseline.
    let mut baselines = [NOW_TOP + t.baseline(), c_top + c.baseline()].into_iter();
    if let Some(feels) = f.now.feels_like {
        let l = lay(
            &format!(
                "{} {}",
                tr("Feels like"),
                isolated(&model::temperature(feels, fahrenheit))
            ),
            Style::CAPTION,
        )?;
        let base = baselines.next().unwrap_or_default();
        l.draw(
            dc,
            at(width - l.size().w, l.size().w),
            base - l.baseline(),
            secondary,
        )?;
    }
    if let Some(rain) = f.next_hours(now).first().and_then(|h| h.rain) {
        let l = lay(
            &format!("{} {}", tr("Rain"), isolated(&format!("{rain}%"))),
            Style::CAPTION,
        )?;
        let base = baselines.next().unwrap_or_default();
        l.draw(
            dc,
            at(width - l.size().w, l.size().w),
            base - l.baseline(),
            secondary,
        )?;
    }
    Ok(())
}

/// The forecast's attribution, a link, at the start of its line: the
/// secondary text underlined, the primary under the pointer (the accent
/// is not a text colour: `02` §1, and it reads under 4.5:1 on light).
fn paint_link(
    cx: &Context,
    dc: &ID2D1DeviceContext,
    width: f32,
    height: f32,
    over: bool,
) -> Result<()> {
    let l = cx.text.layout(
        tr(model::ATTRIBUTION),
        Style::CAPTION,
        Para::new(cx.direction),
        f32::INFINITY,
    )?;
    let x = if cx.direction == Direction::Rtl {
        width - l.size().w
    } else {
        0.0
    };
    let y = (height - l.size().h) / 2.0;
    let colour = cx.colour(if over { TEXT_PRIMARY } else { TEXT_SECONDARY });
    l.draw(dc, x, y, colour)?;
    rounded(dc, x, y + l.baseline() + 2.0, l.size().w, 1.0, 0.0, colour)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_ui::layout::Direction;
    use vanta_ui::text::Text;

    #[test]
    fn a_path_reads_from_its_drive_to_its_file_in_every_direction() {
        let text = Text::new().unwrap();
        for path in [
            r"D:\Clips\2026\Game.mp4",
            r"D:\مقاطع\ألعاب\يوم 12\الأول.mp4",
            r"C:\Users\x\Videos\لقطات\VANTA",
        ] {
            let shown = path_text(std::path::Path::new(path));
            for (line, direction) in [
                (shown.clone(), Direction::Rtl),
                (shown.clone(), Direction::Ltr),
                (format!("في {shown} الآن"), Direction::Rtl),
            ] {
                let laid = text
                    .layout(&line, Style::BODY, Para::new(direction), 900.0)
                    .unwrap();
                // Every separator right of the one before it.
                let places: Vec<f32> = line
                    .match_indices('\\')
                    .map(|(i, _)| f32::midpoint(laid.caret(i, false).x, laid.caret(i, true).x))
                    .collect();
                assert!(
                    places.len() > 2 && places.windows(2).all(|w| w[1] > w[0]),
                    "{direction:?} {line:?}: {places:?}"
                );
            }
        }
    }
}
