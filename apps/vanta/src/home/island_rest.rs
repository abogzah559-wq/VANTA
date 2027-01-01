//! The island at rest: a slim pill. What plays (a tiny artwork and bars
//! that move), the call (small faces and its time), otherwise the time;
//! and, where the overlay stands at the same place, its readings before
//! that, in the same pill.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use vanta_ui::motion::start_endless;
use vanta_ui::surface::{d2d, ui_color};
use vanta_ui::text::{Para, Style, Text};
use vanta_ui::tokens::{Color, Theme, TEXT_PRIMARY};
use vanta_ui::widgets::picture::draw_pixels_round;
use vanta_ui::widgets::Drawing;
use vanta_ui::Ui;
use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::{AnimationIterationBehavior, ContainerVisual, SpriteVisual};
use windows_numerics::{Matrix3x2, Vector2, Vector3};

use super::island_parts::{self as parts, Image};
use super::island_words as words;
use super::overlay_face as face;
use super::tokens::island as t;

/// Someone in the call, as small as the pill shows them.
#[derive(Clone)]
pub struct Face {
    pub name: String,
    pub picture: Option<Image>,
    pub speaking: bool,
}

impl PartialEq for Face {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.speaking == other.speaking
            && same(&self.picture, &other.picture)
    }
}

/// The same picture, or none in both.
fn same(a: &Option<Image>, b: &Option<Image>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// What the pill itself has to say.
#[derive(Clone, Default)]
pub enum Glance {
    /// Nothing: the overlay's readings are all there is, or nothing is.
    #[default]
    Nothing,
    Time(String),
    Music {
        art: Option<Image>,
    },
    Call {
        faces: Vec<Face>,
        /// How many more there are.
        more: usize,
        time: Option<String>,
    },
}

impl PartialEq for Glance {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Glance::Nothing, Glance::Nothing) => true,
            (Glance::Time(a), Glance::Time(b)) => a == b,
            (Glance::Music { art: a }, Glance::Music { art: b }) => same(a, b),
            (
                Glance::Call { faces, more, time },
                Glance::Call {
                    faces: f,
                    more: m,
                    time: t,
                },
            ) => faces == f && more == m && time == t,
            _ => false,
        }
    }
}

/// The overlay's readings in the pill: laid out as on its own plate, and
/// how large one of its DIPs is in the island's.
#[derive(Clone, Debug, PartialEq)]
pub struct Readings {
    pub laid: face::Laid,
    pub k: f32,
}

/// Everything the pill shows.
#[derive(Clone, Default, PartialEq)]
pub struct Shown {
    pub glance: Glance,
    pub readings: Option<Readings>,
}

impl Shown {
    /// Nothing at all: there is no pill to show.
    pub fn is_empty(&self) -> bool {
        self.glance == Glance::Nothing && self.readings.is_none()
    }
}

/// Where the pill's parts are, DIPs from its start.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Places {
    w: f32,
    h: f32,
    /// The readings' plate, and the line after it.
    readings: f32,
    line: Option<f32>,
    /// The glance's start and end.
    glance: (f32, f32),
}

/// Where the parts go: `readings` (the width and height of their plate,
/// whose own padding is the pill's) and a glance `glance` wide.
fn places(readings: Option<(f32, f32)>, glance: f32) -> Places {
    let Some((w, h)) = readings else {
        let w = (glance + 2.0 * t::PILL_PAD).max(t::PILL_MIN).ceil();
        return Places {
            w,
            h: t::PILL,
            readings: 0.0,
            line: None,
            glance: (t::PILL_PAD, w - t::PILL_PAD),
        };
    };
    let h = h.max(t::PILL);
    if glance <= 0.0 {
        let all = w.max(t::PILL_MIN).ceil();
        return Places {
            w: all,
            h,
            readings: (all - w) / 2.0,
            line: None,
            glance: (all, all),
        };
    }
    let start = w + t::PILL_GAP;
    Places {
        w: (start + glance + t::PILL_PAD).ceil(),
        h,
        readings: 0.0,
        line: Some(w),
        glance: (start, start + glance),
    }
}

fn style() -> Style {
    Style::BODY_STRONG.number()
}

fn measure(text: &Text, s: &str) -> f32 {
    let para = Para::new(vanta_ui::layout::Direction::Ltr).single_line();
    text.measure(s, style(), para, f32::INFINITY)
        .map_or(0.0, |s| s.w.ceil())
}

const BARS: f32 = t::BARS as f32 * t::BAR + (t::BARS as f32 - 1.0) * t::BAR_GAP;

/// How wide `n` faces are, one over the next, and beside them the number of
/// those without one: under a face it could not be read.
fn faces_width(n: usize, number: bool) -> f32 {
    let faces = n as f32 * t::SMALL - n.saturating_sub(1) as f32 * t::SMALL_OVER;
    faces + if number { t::SMALL_GAP + t::SMALL } else { 0.0 }
}

/// The least a glance is wide.
fn width(text: &Text, glance: &Glance) -> f32 {
    match glance {
        Glance::Nothing => 0.0,
        Glance::Time(s) => measure(text, s),
        // They stand at the pill's two ends, as far apart as it is wide.
        Glance::Music { .. } => t::SMALL + 3.0 * t::PILL_GAP + BARS,
        Glance::Call { faces, more, time } => {
            let mut w = faces_width(faces.len(), *more > 0);
            if let Some(time) = time {
                w += t::PILL_GAP + measure(text, time);
            }
            w
        }
    }
}

/// The pill's inside.
pub struct Rest {
    ui: Rc<Ui>,
    /// As large as the pill, in the middle of whatever holds it: the panel
    /// grows round it.
    root: ContainerVisual,
    drawing: Drawing,
    scale: f32,
    shown: Rc<RefCell<Shown>>,
    at: Rc<Cell<Places>>,
    bars: Vec<SpriteVisual>,
    moving: Cell<bool>,
    /// Whether it is seen ([`Rest::run`]).
    runs: Cell<bool>,
}

impl Rest {
    /// In `parent`, which is as wide as the island now.
    pub fn new(ui: &Rc<Ui>, scale: f32, parent: &ContainerVisual) -> Result<Self> {
        let c = ui.compositor();
        let root = c.CreateContainerVisual()?;
        root.SetAnchorPoint(Vector2 { X: 0.5, Y: 0.0 })?;
        root.SetRelativeOffsetAdjustment(Vector3 {
            X: 0.5,
            Y: 0.0,
            Z: 0.0,
        })?;
        parent.Children()?.InsertAtTop(&root)?;
        let shown: Rc<RefCell<Shown>> = Rc::default();
        let at: Rc<Cell<Places>> = Rc::default();
        let text = ui.text()?;
        let drawing = {
            let (shown, at) = (Rc::clone(&shown), Rc::clone(&at));
            Drawing::on(
                ui,
                scale,
                &root,
                (t::PILL_MIN, t::PILL),
                Box::new(move |dc, _| paint(dc, &text, &shown.borrow(), at.get(), scale)),
            )?
        };
        let mut bars = Vec::new();
        for i in 0..t::BARS {
            let bar = c.CreateSpriteVisual()?;
            bar.SetScale(standing(i))?;
            bar.SetSize(Vector2 {
                X: t::BAR,
                Y: t::BARS_HIGH,
            })?;
            bar.SetCenterPoint(Vector3 {
                X: 0.0,
                Y: t::BARS_HIGH / 2.0,
                Z: 0.0,
            })?;
            bar.SetIsVisible(false)?;
            root.Children()?.InsertAtTop(&bar)?;
            bars.push(bar);
        }
        Ok(Self {
            ui: Rc::clone(ui),
            root,
            drawing,
            scale,
            shown,
            at,
            bars,
            moving: Cell::new(false),
            runs: Cell::new(false),
        })
    }

    /// It is seen from now on, or not: its bars move only while it is.
    pub fn run(&self, on: bool) -> Result<()> {
        if self.runs.replace(on) == on {
            return Ok(());
        }
        self.place_bars()
    }

    /// Lays out and draws what it shows once more, in other fonts or
    /// colours.
    pub fn again(&self) -> Result<()> {
        let shown = self.shown.take();
        self.show(shown)
    }

    /// The pill's size for what it shows.
    pub fn size(&self) -> (f32, f32) {
        let at = self.at.get();
        (at.w.max(t::PILL_MIN), at.h.max(t::PILL))
    }

    /// What it shows now (tests).
    pub fn shown(&self) -> Shown {
        self.shown.borrow().clone()
    }

    /// Shows `new`, as large as it has to be for it.
    pub fn show(&self, new: Shown) -> Result<()> {
        if *self.shown.borrow() == new {
            return Ok(());
        }
        let text = self.ui.text()?;
        let readings = new
            .readings
            .as_ref()
            .map(|r| (r.laid.w * r.k, r.laid.h * r.k));
        let at = places(readings, width(&text, &new.glance));
        self.at.set(at);
        *self.shown.borrow_mut() = new;
        let size = self.size();
        self.root.SetSize(Vector2 {
            X: size.0,
            Y: size.1,
        })?;
        self.drawing.resize_at(self.scale, size)?;
        self.drawing.repaint()?;
        self.place_bars()
    }

    /// The bars of what plays, at the glance's end.
    fn place_bars(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let on = matches!(shown.glance, Glance::Music { .. });
        let at = self.at.get();
        let rtl = words::is_arabic();
        let colour = self
            .ui
            .compositor()
            .CreateColorBrushWithColor(ui_color(bars_colour(&shown.glance).unwrap_or(ink())))?;
        for (i, bar) in self.bars.iter().enumerate() {
            bar.SetIsVisible(on)?;
            let x = at.glance.1 - BARS + i as f32 * (t::BAR + t::BAR_GAP);
            let x = if rtl { at.w - x - t::BAR } else { x };
            bar.SetOffset(Vector3 {
                X: x,
                Y: (at.h - t::BARS_HIGH) / 2.0,
                Z: 0.0,
            })?;
            bar.SetBrush(&colour)?;
        }
        let moves = on && self.runs.get();
        if self.moving.replace(moves) == moves {
            return Ok(());
        }
        let motion = self.ui.motion();
        let name = HSTRING::from("Scale.Y");
        for (i, bar) in self.bars.iter().enumerate() {
            bar.StopAnimation(&name)?;
            bar.SetScale(standing(i))?;
            if moves && !motion.reduced() {
                // Each its own bounce, as the reference's.
                let a = motion.keyframes(
                    t::BOUNCE * (1.0 + 0.17 * i as f32),
                    &[(0.0, 0.35), (0.3, 1.0), (0.6, 0.5), (1.0, 0.35)],
                )?;
                a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
                start_endless(&bar.cast()?, "Scale.Y", &a.cast()?)?;
            }
        }
        Ok(())
    }
}

/// The bar `i` as it is when none moves.
fn standing(i: usize) -> Vector3 {
    Vector3 {
        X: 1.0,
        Y: [0.5, 1.0, 0.7, 0.4][i % 4],
        Z: 1.0,
    }
}

/// The bars take the artwork's colour, light enough to be seen.
fn bars_colour(glance: &Glance) -> Option<Color> {
    let Glance::Music { art: Some(art) } = glance else {
        return None;
    };
    let c = parts::colour_of(art)?;
    let high = c.r.max(c.g).max(c.b).max(0.01);
    let up = |v: f32| (v / high * 0.75 + 0.25).min(1.0);
    Some(Color {
        r: up(c.r),
        g: up(c.g),
        b: up(c.b),
        a: 1.0,
    })
}

fn ink() -> Color {
    TEXT_PRIMARY.get(Theme::Dark)
}

fn paint(
    dc: &ID2D1DeviceContext,
    text: &Text,
    shown: &Shown,
    at: Places,
    scale: f32,
) -> Result<()> {
    let rtl = words::is_arabic();
    let turned = |x: f32, w: f32| if rtl { at.w - x - w } else { x };
    let middle = at.h / 2.0;
    if let Some(r) = &shown.readings {
        let (w, h) = (r.laid.w * r.k, r.laid.h * r.k);
        let place = Matrix3x2 {
            M11: r.k,
            M12: 0.0,
            M21: 0.0,
            M22: r.k,
            M31: turned(at.readings, w),
            M32: middle - h / 2.0,
        };
        let mut before = Matrix3x2::default();
        // SAFETY: drawing calls on a context in BeginDraw; the transform is
        // given back after.
        unsafe {
            dc.GetTransform(&mut before);
            dc.SetTransform(&(place * before));
        }
        let painted = super::overlay::paint(dc, &r.laid, text, scale * r.k);
        // SAFETY: as above.
        unsafe { dc.SetTransform(&before) };
        painted?;
    }
    if let Some(x) = at.line {
        let px = 1.0 / scale;
        let left = (turned(x, px) * scale).round() / scale;
        // SAFETY: drawing calls on a context in BeginDraw.
        unsafe {
            let brush = dc.CreateSolidColorBrush(&d2d(ink().with_alpha(0.18)), None)?;
            dc.FillRectangle(
                &D2D_RECT_F {
                    left,
                    top: middle - t::PILL_LINE / 2.0,
                    right: left + px,
                    bottom: middle + t::PILL_LINE / 2.0,
                },
                &brush,
            );
        }
    }
    let (start, end) = at.glance;
    let word = |s: &str, x: f32, wide: f32, colour: Color| -> Result<()> {
        let para = Para::new(vanta_ui::layout::Direction::Ltr).single_line();
        let l = text.layout(s, style(), para, f32::INFINITY)?;
        let x = turned(x, wide) + (wide - l.size().w) / 2.0;
        l.draw(dc, x, middle + l.cap_height() / 2.0 - l.baseline(), colour)
    };
    match &shown.glance {
        Glance::Nothing => Ok(()),
        Glance::Time(s) => word(s, start, end - start, ink()),
        Glance::Music { art } => {
            let (x, y, s) = (turned(start, t::SMALL), middle - t::SMALL / 2.0, t::SMALL);
            match art {
                Some(art) => draw_pixels_round(dc, art, (x, y, s, s), t::SMALL_RADIUS),
                None => parts::note(dc, (x + s / 2.0, middle), s, ink()),
            }
        }
        Glance::Call { faces, more, time } => {
            let r = t::SMALL / 2.0;
            let step = t::SMALL - t::SMALL_OVER;
            // The first one lies over the next.
            if *more > 0 {
                let at = start + faces_width(faces.len(), true) - t::SMALL;
                let x = turned(at, t::SMALL) + r;
                parts::count(dc, text, *more, (x, middle), r)?;
            }
            for (i, f) in faces.iter().enumerate().rev() {
                let x = turned(start + i as f32 * step, t::SMALL) + r;
                parts::face(dc, text, f.picture.as_ref(), &f.name, (x, middle), r)?;
                if f.speaking {
                    parts::ring(dc, (x, middle), r, 2.0, t::SPEAKS)?;
                }
            }
            match time {
                Some(time) => {
                    let w = measure(text, time);
                    word(time, end - w, w, t::SPEAKS)
                }
                None => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pill_is_as_wide_as_what_it_shows_and_never_a_dot() {
        let at = places(None, 30.0);
        assert_eq!((at.w, at.h), (t::PILL_MIN, t::PILL));
        // What it shows runs from one end to the other.
        assert_eq!(at.glance, (t::PILL_PAD, t::PILL_MIN - t::PILL_PAD));
        let at = places(None, 200.0);
        assert_eq!(at.w, 200.0 + 2.0 * t::PILL_PAD);
    }

    #[test]
    fn the_overlays_readings_and_its_own_never_touch() {
        let at = places(Some((180.0, 26.0)), 40.0);
        let line = at.line.unwrap();
        assert!(at.readings + 180.0 <= line && line < at.glance.0);
        assert!(at.glance.1 + t::PILL_PAD <= at.w);
        assert_eq!(at.h, t::PILL);
        // Readings alone: in the middle, no line.
        let at = places(Some((80.0, 40.0)), 0.0);
        assert_eq!((at.w, at.h, at.line), (t::PILL_MIN, 40.0, None));
        assert_eq!(at.readings, (t::PILL_MIN - 80.0) / 2.0);
    }

    #[test]
    fn faces_lie_one_over_the_next() {
        assert_eq!(faces_width(0, false), 0.0);
        assert_eq!(faces_width(1, false), t::SMALL);
        let two = faces_width(2, false);
        assert_eq!(two, 2.0 * t::SMALL - t::SMALL_OVER);
        // The number of the others is beside them, whole.
        assert!(faces_width(2, true) > two + t::SMALL);
    }
}
