//! What a capture looks like among others (`05` C8), in the gallery and in
//! the capture panel: its picture, how long it is, and two lines about it.
//! The pointer moving over a video's picture goes through it: the frame of
//! that moment shows, with a line under it that says how far it is.
//!
//! `#![allow(unsafe_code)]`: the length and the line, drawn with Direct2D.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use vanta_capture::names::What;
use vanta_capture::shelf::Shot;
use vanta_ui::icon::{draw, Icon};
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{Align, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::surface::{d2d, Paint};
use vanta_ui::text::Style;
use vanta_ui::tokens::{
    radius, space, Color, Theme, BG_INSET, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY,
};
use vanta_ui::ui::Ui;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::frame::Tile;
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::picture::{draw_pixels_round, Pixels};
use vanta_ui::widgets::{Access, Context, Drawing, Pin, Widget};
use vanta_ui::window::Window;
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ROUNDED_RECT};
use windows::UI::Composition::ContainerVisual;

use super::capture_frames::{self, Cover, Watch};
use super::capture_shelf::{length_words, time_words};
use super::health_clean::bytes as size_words;
use crate::i18n::tr;

/// Between a tile's edge and what it holds.
pub const INSET: f32 = space::SCALE[2];
/// How long the pointer rests on a video before it is read.
const REST: Duration = Duration::from_millis(150);
/// The icon of a file that has no picture.
const NO_PICTURE: f32 = 24.0;
/// The length's plate, how dark it is, and the line under a frame.
const PILL_PAD: f32 = space::SCALE[1];
const PILL_DARK: f32 = 0.7;
const LINE: f32 = 3.0;
/// A favourite's star on its picture, and the room round it.
const STAR: f32 = 14.0;
const STAR_PAD: f32 = space::SCALE[1];

/// The icon of what was captured.
pub fn icon_of(what: What) -> Icon {
    match what {
        What::Clip => Icon::RotateCcwClock,
        What::Recording => Icon::Video,
        What::Screenshot => Icon::Camera,
    }
}

/// What it is called.
pub fn kind_words(what: What) -> &'static str {
    match what {
        What::Clip => tr("Clip"),
        What::Recording => tr("Recording"),
        What::Screenshot => tr("Screenshot"),
    }
}

/// A capture's picture, as wide as its place and of a screen's shape.
#[derive(Clone)]
pub struct Thumb(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    shows: Rc<RefCell<Shows>>,
    drawing: RefCell<Option<Drawing>>,
}

/// What it shows now.
struct Shows {
    icon: Icon,
    /// A star on it.
    favourite: bool,
    cover: Cover,
    /// The frame under the pointer, and how far through the video.
    frame: Option<(Rc<Pixels>, f32)>,
}

impl Thumb {
    fn new(cx: &Rc<Context>, tree: &mut Tree, shot: &Shot) -> Result<Self> {
        let shape = |space: Size| {
            let w = if space.w.is_finite() { space.w } else { 0.0 };
            Size::new(w, (w * 9.0 / 16.0).round())
        };
        let leaf = Kind::Leaf(Leaf::Measured(Rc::new(shape)));
        let node = tree.add(leaf, Props::aligned(Align::Stretch, Align::Start));
        Ok(Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            node,
            root: cx.ui.compositor().CreateContainerVisual()?,
            shows: Rc::new(RefCell::new(Shows {
                icon: icon_of(shot.what),
                favourite: shot.favourite,
                cover: Cover::default(),
                frame: None,
            })),
            drawing: RefCell::default(),
        })))
    }

    fn set_cover(&self, cover: &Cover) -> Result<()> {
        self.0.shows.borrow_mut().cover = cover.clone();
        self.0.repaint()
    }

    /// The frame of the moment under the pointer, or the picture again.
    fn set_frame(&self, frame: Option<(Rc<Pixels>, f32)>) -> Result<()> {
        let same = frame.is_none() && self.0.shows.borrow().frame.is_none();
        self.0.shows.borrow_mut().frame = frame;
        if same {
            return Ok(());
        }
        self.0.repaint()
    }

    /// How far through the video the frame it shows is (tests).
    pub fn at(&self) -> Option<f32> {
        self.0.shows.borrow().frame.as_ref().map(|(_, at)| *at)
    }
}

impl Inner {
    fn repaint(&self) -> Result<()> {
        match self.drawing.borrow().as_ref() {
            Some(d) => d.repaint(),
            None => Ok(()),
        }
    }

    fn paint(&self) -> Paint {
        let (cx, shows) = (Rc::clone(&self.cx), Rc::clone(&self.shows));
        Box::new(move |dc, size| {
            let (w, h) = (size.Width, size.Height);
            let shows = shows.borrow();
            let corner = radius::MD;
            let frame = shows.frame.as_ref().map(|(p, _)| p);
            match frame.or(shows.cover.picture.as_ref()) {
                Some(p) => draw_pixels_round(dc, p, (0.0, 0.0, w, h), corner)?,
                None => {
                    plate(dc, (0.0, 0.0, w, h), corner, cx.colour(BG_INSET))?;
                    let at = ((w - NO_PICTURE) / 2.0, (h - NO_PICTURE) / 2.0);
                    let colour = cx.colour(TEXT_TERTIARY);
                    draw(dc, shows.icon, at, NO_PICTURE, colour, cx.direction)?;
                }
            }
            if let Some((_, at)) = &shows.frame {
                let y = h - corner - LINE;
                let room = w - 2.0 * corner;
                let light = TEXT_PRIMARY.get(Theme::Dark);
                let behind = black(PILL_DARK);
                plate(dc, (corner, y, room, LINE), LINE / 2.0, behind)?;
                let far = (room * at).max(LINE);
                return plate(dc, (corner, y, far, LINE), LINE / 2.0, light);
            }
            let light = TEXT_PRIMARY.get(Theme::Dark);
            if shows.favourite {
                let side = STAR + 2.0 * STAR_PAD;
                let (x, y) = (cx.x(space::SCALE[1], side, w), space::SCALE[1]);
                plate(dc, (x, y, side, side), radius::SM, black(PILL_DARK))?;
                let at = (x + STAR_PAD, y + STAR_PAD);
                draw(dc, Icon::Star, at, STAR, light, cx.direction)?;
            }
            let Some(seconds) = shows.cover.seconds else {
                return Ok(());
            };
            let words = length_words(seconds);
            let para = cx.para().single_line();
            let text = cx.text.layout(&words, Style::MICRO, para, f32::INFINITY)?;
            let (tw, th) = (text.size().w.ceil(), text.size().h);
            let pw = tw + 2.0 * PILL_PAD;
            let from_end = space::SCALE[1];
            let x = cx.x(w - pw - from_end, pw, w);
            let y = h - th - from_end;
            plate(dc, (x, y, pw, th), radius::SM, black(PILL_DARK))?;
            text.draw(dc, x + PILL_PAD, y, light)
        })
    }
}

fn black(a: f32) -> Color {
    Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a,
    }
}

/// A plate of `colour` at `(x, y, w, h)`, its corners `corner` in radius.
fn plate(
    dc: &ID2D1DeviceContext,
    (x, y, w, h): (f32, f32, f32, f32),
    corner: f32,
    colour: Color,
) -> Result<()> {
    let shape = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        radiusX: corner,
        radiusY: corner,
    };
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
        dc.FillRoundedRectangle(&shape, &brush);
    }
    Ok(())
}

impl Widget for Thumb {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        scene.show(tree, me.node, &me.root)?;
        let r = tree.absolute(me.node);
        let drawing = Drawing::new(&me.cx, &me.root, (r.w, r.h), me.paint())?;
        *me.drawing.borrow_mut() = Some(drawing);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let r = tree.absolute(self.0.node);
        match self.0.drawing.borrow().as_ref() {
            Some(d) => d.resize(&self.0.cx, (r.w, r.h)),
            None => Ok(()),
        }
    }

    fn interactive(&self, _map: &mut HashMap<NodeId, Interactive>) {}

    fn input(&self, _window: &Window, _event: &Event) -> Result<bool> {
        Ok(false)
    }

    /// Its tile says what it is.
    fn access(&self, _out: &mut Vec<Access>) {}

    fn pin(&self, _pin: Option<Pin>) -> Result<()> {
        Ok(())
    }
}

/// A capture among others.
#[derive(Clone)]
pub struct CaptureTile {
    pub shot: Shot,
    pub tile: Tile,
    pub thumb: Thumb,
    /// The button that opens its menu.
    pub more: Option<Button>,
}

/// Makes the tile of `shot`: under its picture `title`, and `line` in a
/// smaller hand; with a button for its menu when `has_menu`. Put its node
/// in the tree.
pub fn build(
    b: &mut Builder,
    shot: &Shot,
    (title, line): (&str, &str),
    has_menu: bool,
) -> Result<CaptureTile> {
    let cx = Rc::clone(b.cx());
    let kind = kind_words(shot.what);
    let name = [title, line].join(", ");
    let tile = Tile::new(&cx, b.tree(), &name, space::SCALE[2])?
        .rounded(radius::LG)
        .inset(b.tree(), INSET);
    let thumb = Thumb::new(&cx, b.tree(), shot)?;
    let node = thumb.node();
    b.tree().append(tile.content(), node);

    let row = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[1]).align(Align::Center)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    let words = b.tree().add(
        Kind::Stack(Stack::column().gap(0.0)),
        Props {
            flex: 1.0,
            ..Props::default()
        },
    );
    let top = Label::new(&cx, b.tree(), title, Style::BODY_STRONG, TEXT_PRIMARY).unread();
    let under = Label::new(&cx, b.tree(), line, Style::CAPTION, TEXT_SECONDARY).unread();
    for label in [top, under] {
        b.tree().append(words, label.node());
        b.still(label);
    }
    b.tree().append(row, words);
    b.tree().append(tile.content(), row);
    let says = if shot.favourite {
        tr("Favourite")
    } else {
        kind
    };
    let tile = tile.describe(says);
    b.live(tile.clone());
    b.still(thumb.clone());
    // Over the tile: it is pressed by itself.
    let more = if has_menu {
        let named = tr("More");
        let more = IconButton::new(&cx, b.tree(), Icon::Ellipsis, named, Variant::Ghost)?;
        b.tree().append(row, more.node());
        b.live(more.clone());
        Some(more)
    } else {
        None
    };

    let ui = Rc::clone(&cx.ui);
    let (shown, told) = (thumb.clone(), tile.clone());
    capture_frames::cover(&ui, &shot.path, move |cover| {
        // The picture has it drawn on it.
        if let Some(seconds) = cover.seconds {
            told.set_description(&[says, &length_words(seconds)].join(", "));
        }
        if let Err(e) = shown.set_cover(cover) {
            crate::log::error("capture", &e);
        }
    });
    if shot.what != What::Screenshot {
        goes_through(&ui, &tile, &thumb, &shot.path);
    }
    Ok(CaptureTile {
        shot: shot.clone(),
        tile,
        thumb,
        more,
    })
}

/// "Clip · 84 MB".
pub fn kind_and_size(shot: &Shot) -> String {
    [kind_words(shot.what), &size_words(shot.size)].join(" · ")
}

/// "21:05", as the clock is set.
pub fn time_of(shot: &Shot) -> String {
    time_words(shot.made)
}

/// The pointer on a video's tile.
struct Through {
    ui: Rc<Ui>,
    thumb: Thumb,
    file: std::path::PathBuf,
    /// Where it is, of the picture's width.
    at: Cell<Option<f32>>,
    /// Another rest begins.
    turn: Cell<u64>,
    watch: RefCell<Option<Watch>>,
}

impl Through {
    fn show(&self) {
        let at = self.at.get();
        let frame = {
            let watch = self.watch.borrow();
            at.and_then(|at| Some((watch.as_ref()?.at(at)?, at)))
        };
        if let Err(e) = self.thumb.set_frame(frame) {
            crate::log::error("capture", &e);
        }
    }

    /// The pointer rested on it: the frames are made.
    fn rested(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let watch = capture_frames::watch(&self.ui, &self.file, move || {
            if let Some(me) = weak.upgrade() {
                me.show();
            }
        });
        *self.watch.borrow_mut() = Some(watch);
        self.show();
    }
}

fn goes_through(ui: &Rc<Ui>, tile: &Tile, thumb: &Thumb, file: &Path) {
    let me = Rc::new(Through {
        ui: Rc::clone(ui),
        thumb: thumb.clone(),
        file: file.to_path_buf(),
        at: Cell::new(None),
        turn: Cell::new(0),
        watch: RefCell::default(),
    });
    tile.on_pointer(move |p| {
        let Some((x, _)) = p else {
            me.turn.set(me.turn.get() + 1);
            me.at.set(None);
            me.watch.borrow_mut().take();
            return me.show();
        };
        let wide = me.thumb.0.drawing.borrow().as_ref().map_or(0.0, |d| {
            let size = d.surface().size();
            size.Width
        });
        let share = ((x - INSET) / wide.max(1.0)).clamp(0.0, 1.0);
        let first = me.at.replace(Some(share)).is_none();
        if !first {
            return me.show();
        }
        let turn = me.turn.get() + 1;
        me.turn.set(turn);
        let weak = Rc::downgrade(&me);
        let rests = me.ui.after(REST, move || {
            if let Some(me) = weak.upgrade().filter(|m| m.turn.get() == turn) {
                me.rested();
            }
        });
        if let Err(e) = rests {
            crate::log::error("capture", &e);
        }
    });
}
