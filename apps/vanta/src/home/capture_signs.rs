//! What is on the screen of a recording (`05` C6): the seconds before it
//! begins, and a red dot while it runs (a setting; off at first).
//!
//! Both are small windows of their own that the pointer goes through and
//! that Windows leaves out of every capture (`WDA_EXCLUDEFROMCAPTURE`), so
//! neither is ever in a video. The seconds are in the middle of the screen
//! that will be recorded. The dot is in one of its corners: the first that
//! is not over what is recorded, a window or a part of the screen; with a
//! whole screen recorded, the one where Windows has its close buttons.
//!
//! `#![allow(unsafe_code)]`: a window's place and its display affinity.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vanta_capture::source::Source;
use vanta_capture::win::screens;
use vanta_core::settings::Settings;
use vanta_ui::access::Snapshot;
use vanta_ui::glass::{self, Backdrop, Kind as GlassKind, Material};
use vanta_ui::layout::{Align, Kind, Leaf, NodeId, Props, Size, Tree};
use vanta_ui::motion::Animated;
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::motion::{LEAVE_SHARE, POP};
use vanta_ui::tokens::{picker, space, DANGER, TEXT_PRIMARY};
use vanta_ui::view::{Build, View};
use vanta_ui::widgets::{centred, Access, Context, Drawing, Look, Plate, Role, Widget};
use vanta_ui::{Ui, Window};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WM_DISPLAYCHANGE,
};
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use crate::i18n::{tr, trf};
use crate::recorder::State;
use crate::recorder_host::{self, Status};

/// The seconds' plate, DIPs; round it is room for its shadow.
const PLATE: f32 = 112.0;
const ROOM: f32 = 2.0 * space::SCALE[6];
/// The number on it is this many times the largest text's size: it is read
/// from anywhere on the screen.
const BIG: f32 = 2.0;
/// A new second comes in from this share of its size.
const SMALL: f32 = 0.8;

/// The dot with its ring, the dot, and the hole it has while the recording
/// is paused, DIPs; and how far it is from the screen's edges.
const RINGED: f32 = 16.0;
const DOT: f32 = 12.0;
const HOLE: f32 = 4.0;
const EDGE: f32 = space::SCALE[3];

/// What is on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sign {
    /// The recording begins then.
    Seconds(Instant),
    /// It runs, or is paused.
    Dot { held: bool },
}

/// The screen a sign is on, physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub screen: RECT,
    /// Its pixels to a DIP.
    pub scale: f32,
    /// What is recorded of it.
    pub taken: RECT,
}

struct Shown {
    sign: Sign,
    window: Window,
    view: View,
    face: Face,
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
    static FAKE: RefCell<Option<Place>> = const { RefCell::new(None) };
}

/// Tests: this is what is recorded, and Windows is not asked.
pub fn use_fake(place: Option<Place>) {
    FAKE.with(|f| *f.borrow_mut() = place);
}

/// What the screen shows with the recorder like this.
pub fn wanted(status: &Status, s: &Settings) -> Option<Sign> {
    match status.state {
        State::Recording if s.capture_dot => Some(Sign::Dot { held: false }),
        State::Held if s.capture_dot => Some(Sign::Dot { held: true }),
        State::Recording | State::Held => None,
        _ => status.counts.map(Sign::Seconds),
    }
}

/// Whether one is on the screen: the app keeps its UI while one is.
pub fn showing() -> bool {
    SHOWN.with(|s| s.borrow().is_some())
}

/// The sign's window, and what it is for assistive technology (tests).
pub fn window() -> Option<(Window, Option<Snapshot>)> {
    SHOWN.with(|s| {
        let s = s.borrow();
        s.as_ref().map(|s| (s.window.clone(), s.view.snapshot()))
    })
}

/// Shows what there is to show now, with `ui`, made only then; true while
/// something is.
pub fn follow(ui: &dyn Fn() -> Result<Rc<Ui>>) -> Result<bool> {
    let sign = wanted(&recorder_host::status(), &super::capture_page::saved());
    if sign == SHOWN.with(|s| s.borrow().as_ref().map(|s| s.sign)) {
        return Ok(sign.is_some());
    }
    let had = let_go();
    let Some(sign) = sign else {
        if had {
            if let Some(app) = super::App::running() {
                app.toasts_gone();
            }
        }
        return Ok(false);
    };
    let ui = ui()?;
    let made = make(&ui, sign, place())?;
    SHOWN.with(|s| *s.borrow_mut() = Some(made));
    if let Sign::Seconds(until) = sign {
        tick(&ui, until);
    }
    Ok(true)
}

/// [`follow`], where the UI is there: a setting changed, or the screens.
pub fn again() {
    let done = follow(&|| Ui::current().ok_or_else(windows::core::Error::empty));
    if let Err(e) = done {
        crate::log::error("capture", &e);
    }
}

/// Takes it away; false when there was none.
pub fn let_go() -> bool {
    let shown = SHOWN.with(|s| s.borrow_mut().take());
    let Some(shown) = shown else {
        return false;
    };
    shown.window.close();
    true
}

/// The second there is to show before `until`: 1 in the last one.
fn second(until: Instant, now: Instant) -> u64 {
    let left = until.saturating_duration_since(now);
    (left + Duration::from_millis(999)).as_secs().max(1)
}

/// How long the second shown before `until` lasts.
fn rest(until: Instant, now: Instant) -> Duration {
    let left = until.saturating_duration_since(now);
    let whole = Duration::from_secs(second(until, now) - 1);
    // Windows' timers may come a little early.
    left.saturating_sub(whole) + Duration::from_millis(5)
}

/// Has the seconds before `until` go on.
fn tick(ui: &Rc<Ui>, until: Instant) {
    let now = Instant::now();
    if now >= until {
        return;
    }
    let next = move || {
        let face = SHOWN.with(|s| {
            let s = s.borrow();
            let same = s.as_ref().filter(|s| s.sign == Sign::Seconds(until));
            same.map(|s| s.face.clone())
        });
        let (Some(face), Some(ui)) = (face, Ui::current()) else {
            return;
        };
        if let Err(e) = face.says(second(until, Instant::now())) {
            crate::log::error("capture", &e);
        }
        tick(&ui, until);
    };
    if let Err(e) = ui.after(rest(until, now), next) {
        crate::log::error("capture", &e);
    }
}

/// Where what is recorded is.
fn place() -> Place {
    if let Some(fake) = FAKE.with(|f| *f.borrow()) {
        return fake;
    }
    let source = recorder_host::source().unwrap_or_default();
    let screen = match &source {
        Source::Window { handle, .. } => screens::of_window(*handle),
        Source::Screen(name) | Source::Part { screen: name, .. } => screens::named(name),
    };
    let Ok(screen) = screen.inspect_err(|e| crate::log::error("capture", e)) else {
        return Place {
            screen: RECT::default(),
            scale: 1.0,
            taken: RECT::default(),
        };
    };
    let rect = screen.rect;
    let taken = match source {
        Source::Screen(_) => rect,
        Source::Part { area, .. } => {
            let (x, y) = (rect.left + area.x, rect.top + area.y);
            RECT {
                left: x,
                top: y,
                right: x + area.w as i32,
                bottom: y + area.h as i32,
            }
        }
        Source::Window { handle, .. } => {
            let mut r = rect;
            // SAFETY: a valid out pointer; a stale window is refused, and
            // `r` stays the screen.
            unsafe {
                let _ = GetWindowRect(HWND(handle as *mut _), &mut r);
            }
            r
        }
    };
    Place {
        screen: rect,
        scale: super::bar::monitor_scale(HMONITOR(screen.monitor as *mut _)).max(1.0),
        taken,
    }
}

/// `side` pixels square in the middle of `screen`.
fn middle(screen: RECT, side: i32) -> RECT {
    let left = (screen.left + screen.right - side) / 2;
    let top = (screen.top + screen.bottom - side) / 2;
    square(left, top, side)
}

fn square(left: i32, top: i32, side: i32) -> RECT {
    RECT {
        left,
        top,
        right: left + side,
        bottom: top + side,
    }
}

/// `side` pixels square in the corner of `at`'s screen, `edge` in from its
/// edges, that is not over what is recorded (see the module).
fn corner(at: &Place, side: i32, edge: i32, rtl: bool) -> RECT {
    let (s, t) = (at.screen, at.taken);
    let (left, right) = (s.left + edge, s.right - edge - side);
    let (top, bottom) = (s.top + edge, s.bottom - edge - side);
    let (first, other) = if rtl { (left, right) } else { (right, left) };
    let corners = [(first, top), (other, top), (first, bottom), (other, bottom)];
    let corners = corners.map(|(x, y)| square(x, y, side));
    let over =
        |r: &RECT| r.left < t.right && r.right > t.left && r.top < t.bottom && r.bottom > t.top;
    corners.into_iter().find(|r| !over(r)).unwrap_or(corners[0])
}

fn make(ui: &Rc<Ui>, sign: Sign, at: Place) -> Result<Shown> {
    let theme = super::appearance::theme();
    let side = match sign {
        Sign::Seconds(_) => PLATE + 2.0 * ROOM,
        Sign::Dot { .. } => RINGED,
    };
    let px = |v: f32| (v * at.scale).round() as i32;
    let rect = match sign {
        Sign::Seconds(_) => middle(at.screen, px(side)),
        Sign::Dot { .. } => corner(&at, px(side), px(EDGE), crate::i18n::is_arabic()),
    };
    let window = Window::overlay(ui, rect, theme, at.scale)?;
    if let Some(hwnd) = window.hwnd() {
        // SAFETY: a window of this thread.
        unsafe {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
    }
    window.on_message(WM_DISPLAYCHANGE, |_, _| {
        let Some(poster) = Ui::current().and_then(|ui| ui.poster().ok()) else {
            return;
        };
        poster.post(|| {
            let_go();
            again();
        });
    });
    let slot: Rc<RefCell<Option<Face>>> = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            let face = Face::new(&cx, b.tree(), sign, side)?;
            let page = b.page();
            b.tree().append(page, face.node());
            *slot.borrow_mut() = Some(face.clone());
            b.still(face);
            Ok(())
        })
    };
    let (direction, words) = (super::direction(), super::menu::words());
    let view = View::new(ui, &window, theme, direction, words, build)?;
    let face = slot.borrow().clone();
    let face = face.ok_or_else(windows::core::Error::empty)?;
    window.show(false);
    Ok(Shown {
        sign,
        window,
        view,
        face,
    })
}

/// What a sign shows. Cloning gives another handle to the same one.
#[derive(Clone)]
struct Face(Rc<FaceInner>);

struct FaceInner {
    cx: Rc<Context>,
    node: NodeId,
    sign: Sign,
    /// The second it says.
    says: Rc<RefCell<String>>,
    root: ContainerVisual,
    number: RefCell<Option<Number>>,
    /// The dot's plates, or the seconds' glass, kept while they show.
    plates: RefCell<Vec<Plate>>,
    glass: RefCell<Option<glass::Plate>>,
}

struct Number {
    drawing: Drawing,
    comes: Animated,
}

impl Face {
    fn new(cx: &Rc<Context>, tree: &mut Tree, sign: Sign, side: f32) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(side, side))),
            Props::aligned(Align::Start, Align::Start),
        );
        let says = match sign {
            Sign::Seconds(until) => second(until, Instant::now()).to_string(),
            Sign::Dot { .. } => String::new(),
        };
        Ok(Self(Rc::new(FaceInner {
            root: cx.ui.compositor().CreateContainerVisual()?,
            cx: Rc::clone(cx),
            node,
            sign,
            says: Rc::new(RefCell::new(says)),
            number: RefCell::default(),
            plates: RefCell::default(),
            glass: RefCell::default(),
        })))
    }

    /// The second is another.
    fn says(&self, second: u64) -> Result<()> {
        let second = second.to_string();
        if self.0.says.replace(second.clone()) == second {
            return Ok(());
        }
        if let Some(number) = self.0.number.borrow().as_ref() {
            number.drawing.repaint()?;
            number.come()?;
        }
        Ok(())
    }

    /// The seconds on their glass.
    fn seconds(&self) -> Result<()> {
        let me = &self.0;
        let plate = glass::Plate::new(
            &me.cx.ui,
            Material::new(GlassKind::Solid),
            Backdrop::Window,
            PLATE / 2.0,
            me.cx.theme,
            me.cx.scale,
        )?;
        plate.set_size(&me.cx.ui, PLATE, PLATE)?;
        plate.visual().SetOffset(v3(ROOM, ROOM))?;
        me.root.Children()?.InsertAtBottom(plate.visual())?;
        let holder = me.cx.container(plate.content())?;
        holder.SetCenterPoint(v3(PLATE / 2.0, PLATE / 2.0))?;
        // Painted with as many pixels as it is large.
        let large = me.cx.ui.compositor().CreateContainerVisual()?;
        large.SetScale(Vector3 {
            X: BIG,
            Y: BIG,
            Z: 1.0,
        })?;
        holder.Children()?.InsertAtTop(&large)?;
        let (cx, says) = (Rc::clone(&me.cx), Rc::clone(&me.says));
        let drawing = Drawing::on(
            &me.cx.ui,
            me.cx.scale * BIG,
            &large,
            (PLATE / BIG, PLATE / BIG),
            Box::new(move |dc, s| {
                let middle = (s.Width / 2.0, s.Height / 2.0);
                let colour = cx.colour(TEXT_PRIMARY);
                centred(&cx, dc, &says.borrow(), Style::DISPLAY, colour, middle)
            }),
        )?;
        let number = Number {
            drawing,
            comes: Animated::new(me.cx.motion(), &holder.cast()?)?,
        };
        number.come()?;
        *me.number.borrow_mut() = Some(number);
        *me.glass.borrow_mut() = Some(plate);
        Ok(())
    }

    /// The dot, ringed so that it shows on anything.
    fn dot(&self, held: bool) -> Result<()> {
        let me = &self.0;
        let ring = me.cx.seen(picker::RING);
        let mut discs = vec![
            (RINGED, ring, Some(me.cx.seen(picker::RING_EDGE))),
            (DOT, me.cx.seen(DANGER), None),
        ];
        if held {
            discs.push((HOLE, ring, None));
        }
        for (across, fill, edge) in discs {
            let plate = Plate::new(&me.cx, &me.root, Look::new(across / 2.0, fill, edge))?;
            let v = plate.visual();
            // It fills the sign: this is how much less it is.
            let inset = (RINGED - across) / 2.0;
            v.SetSize(Vector2 {
                X: -2.0 * inset,
                Y: -2.0 * inset,
            })?;
            v.SetOffset(v3(inset, inset))?;
            me.plates.borrow_mut().push(plate);
        }
        Ok(())
    }
}

impl Number {
    fn come(&self) -> Result<()> {
        self.comes.scale(v3(SMALL, SMALL), None)?;
        self.comes.opacity(0.0, None)?;
        let whole = Vector3 {
            X: 1.0,
            Y: 1.0,
            Z: 1.0,
        };
        self.comes.scale(whole, Some(POP))?;
        self.comes.opacity(1.0, Some(POP.scaled(LEAVE_SHARE)))
    }
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

impl Widget for Face {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        scene.show(tree, me.node, &me.root)?;
        me.root.Children()?.RemoveAll()?;
        me.plates.borrow_mut().clear();
        match me.sign {
            Sign::Seconds(_) => self.seconds(),
            Sign::Dot { held } => self.dot(held),
        }
    }

    fn place(&self, _: &Tree) -> Result<()> {
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let says = match me.sign {
            Sign::Seconds(_) => trf("Recording in {}", &[&me.says.borrow()]),
            Sign::Dot { held: false } => tr("Now recording").to_owned(),
            Sign::Dot { held: true } => tr("Recording paused").to_owned(),
        };
        out.push(Access::new(me.node, Role::Status, says));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RECT = RECT {
        left: 1920,
        top: 0,
        right: 3840,
        bottom: 1080,
    };

    fn of(taken: RECT) -> Place {
        Place {
            screen: SCREEN,
            scale: 1.0,
            taken,
        }
    }

    #[test]
    fn the_dot_is_beside_what_is_recorded_where_there_is_room() {
        let at = |taken, rtl| {
            let r = corner(&of(taken), 16, 12, rtl);
            assert_eq!((r.right - r.left, r.bottom - r.top), (16, 16));
            (r.left, r.top)
        };
        // All of the screen: where the close buttons are.
        assert_eq!(at(SCREEN, false), (3812, 12));
        assert_eq!(at(SCREEN, true), (1932, 12));
        // A window in the right half, and one along the top.
        let right = RECT {
            left: 2880,
            ..SCREEN
        };
        assert_eq!(at(right, false), (1932, 12));
        assert_eq!(at(right, true), (1932, 12));
        let top = RECT {
            bottom: 600,
            ..SCREEN
        };
        assert_eq!(at(top, false), (3812, 1052));
        // One that leaves all corners free.
        assert_eq!(at(square(2500, 300, 400), false), (3812, 12));
    }

    #[test]
    fn the_last_second_is_one() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let at = |left: u64| second(now + ms(left), now);
        assert_eq!([at(3000), at(2999), at(2001)], [3, 3, 3]);
        assert_eq!([at(2000), at(1000), at(1), at(0)], [2, 1, 1, 1]);
        // It comes back just after the next one begins.
        assert_eq!(rest(now + ms(3000), now), ms(1005));
        assert_eq!(rest(now + ms(2400), now), ms(405));
        assert_eq!(rest(now + ms(300), now), ms(305));
    }

    #[test]
    fn a_dot_is_shown_only_when_asked_for() {
        let mut s = Settings::default();
        let mut status = Status::default();
        assert_eq!(wanted(&status, &s), None);
        let soon = Instant::now();
        status.counts = Some(soon);
        status.state = State::Keeping;
        assert_eq!(wanted(&status, &s), Some(Sign::Seconds(soon)));
        status.counts = None;
        status.state = State::Recording;
        assert_eq!(wanted(&status, &s), None);
        s.capture_dot = true;
        assert_eq!(wanted(&status, &s), Some(Sign::Dot { held: false }));
        status.state = State::Held;
        assert_eq!(wanted(&status, &s), Some(Sign::Dot { held: true }));
    }
}
