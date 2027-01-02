//! Choosing the part of a screen to capture (`05` C1: "drag-select with a
//! dimmed overlay, remembered per app").
//!
//! Every screen is dimmed by a window of its own, over everything, and the
//! part is drawn on one of them ([`RegionPicker`]): a drag on another
//! screen draws it there instead. At rest, what can be done with it hangs
//! under it: use it, or cancel. While nothing is drawn yet, the screen the
//! pointer is on says what to do. Enter or a double click uses it too;
//! Escape cancels, and so does another window coming to the front or a
//! change of the screens: a dimmed screen never stays behind.
//!
//! For a screenshot nothing is kept and nothing is asked: the part is taken
//! as soon as it is drawn, as in Windows' own.
//!
//! The part used is kept for the app it was chosen for
//! ([`Settings::capture_parts`]) and is there already the next time, if its
//! screen is connected and it still fits. Whoever asked hears of it only
//! once the windows are gone: nothing of them gets into what is recorded.
//!
//! [`Settings::capture_parts`]: vanta_core::settings::Settings::capture_parts
//!
//! `#![allow(unsafe_code)]`: which window is in front is asked of Windows.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use vanta_capture::source::{MIN_SHOT, MIN_SIDE};
use vanta_core::settings::ScreenPart;
use vanta_ui::access::Snapshot;
use vanta_ui::input::{Event, Key, Mods};
use vanta_ui::layout::{Align, Kind, Props, Size, Stack};
use vanta_ui::motion::{Animated, SNAP};
use vanta_ui::region::{Bounds, Region};
use vanta_ui::text::Style;
use vanta_ui::tokens::{motion::LEAVE_SHARE, space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::{Builder, View};
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::dialog::Popover;
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::layer::Place;
use vanta_ui::widgets::region::RegionPicker;
use vanta_ui::widgets::Widget;
use vanta_ui::{Ui, Window};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, WM_DISPLAYCHANGE};

use crate::i18n::{is_arabic, tr, trf};

/// The least a side of the part measures on the screen, DIPs: its corners
/// and a hand on it have room.
const LEAST: f32 = 64.0;

/// Between what a popover holds and its edges, DIPs: round a sentence, and
/// round buttons alone.
const HINT_PAD: f32 = space::SCALE[4];
const BAR_PAD: f32 = space::SCALE[2];

/// A screen to choose on.
#[derive(Clone, Debug)]
pub struct Screen {
    /// As Windows names it (`\\.\DISPLAY1`).
    pub name: String,
    /// Where it is, physical pixels.
    pub rect: RECT,
    /// Its pixels to a DIP.
    pub scale: f32,
}

impl Screen {
    fn bounds(&self, what: &For) -> Bounds {
        let (least, side) = match what {
            For::App(_) => (LEAST, MIN_SIDE),
            For::Picture => (0.0, MIN_SHOT),
        };
        // Sides are even: a video keeps one colour for four pixels.
        let least = ((least * self.scale / 2.0).ceil() as i32) * 2;
        Bounds {
            w: self.rect.right - self.rect.left,
            h: self.rect.bottom - self.rect.top,
            least: least.max(side as i32),
        }
    }
}

type Done = Box<dyn FnOnce(Option<ScreenPart>)>;

/// What the part is for.
#[derive(Clone)]
enum For {
    /// A recording, of this app (its file name; empty: the desktop).
    App(String),
    /// One picture.
    Picture,
}

struct Open {
    what: For,
    panes: Vec<Pane>,
    done: Cell<Option<Done>>,
}

struct Pane {
    screen: Screen,
    window: Window,
    view: View,
    made: Rc<RefCell<Option<Made>>>,
    fades: Animated,
}

/// What a pane holds.
#[derive(Clone)]
struct Made {
    picker: RegionPicker,
    hint: Popover,
    bar: Popover,
    /// The bar's size, DIPs.
    size: Size,
}

thread_local! {
    static OPEN: RefCell<Option<Rc<Open>>> = RefCell::default();
    /// Stand-ins for the screens (tests).
    static FAKE: RefCell<Option<Vec<Screen>>> = RefCell::default();
}

/// The screens are `screens` from now on, and no window is brought to the
/// front (tests); none: the real ones again.
pub fn use_fake(screens: Option<Vec<Screen>>) {
    // A part is kept with its screen as it is called here.
    crate::screens::use_fake(screens.as_ref().map(|_| Vec::new()));
    FAKE.with(|f| *f.borrow_mut() = screens);
}

fn faked() -> bool {
    FAKE.with(|f| f.borrow().is_some())
}

/// The screens, and which of them the pointer is on.
fn screens() -> Result<(Vec<Screen>, usize)> {
    if let Some(fake) = FAKE.with(|f| f.borrow().clone()) {
        return Ok((fake, 0));
    }
    use vanta_capture::win::screens;
    let all: Vec<Screen> = screens::all()?
        .into_iter()
        .map(|s| Screen {
            scale: super::bar::monitor_scale(HMONITOR(s.monitor as *mut _)).max(1.0),
            name: s.name,
            rect: s.rect,
        })
        .collect();
    let here = screens::under_the_pointer();
    let at = all.iter().position(|s| s.name == here).unwrap_or(0);
    Ok((all, at))
}

/// The part kept for `app` (its file name; empty: the desktop).
pub fn remembered(app: &str) -> Option<ScreenPart> {
    let dir = vanta_core::paths::data_dir()?;
    let mut s = vanta_core::settings::load_settings(&dir);
    let mut part = s.capture_parts.remove(&app.to_lowercase())?;
    part.screen = crate::screens::device(&part.screen);
    Some(part)
}

fn remember(app: &str, part: &ScreenPart) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    let mut part = part.clone();
    part.screen = crate::screens::path(&part.screen);
    s.capture_parts.insert(app.to_lowercase(), part);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("capture", &e);
    }
}

/// Has the user choose a part of a screen for `app` (its file name; empty:
/// the desktop), beginning from the one kept for it. `done` hears of it
/// once the windows are gone; none: cancelled. One already open is
/// cancelled first.
pub fn open(app: &str, done: impl FnOnce(Option<ScreenPart>) + 'static) -> Result<()> {
    begin(For::App(app.to_owned()), Box::new(done))
}

/// Has the user draw a part of a screen for a screenshot: the first one
/// drawn is it.
pub fn open_for_a_picture(done: impl FnOnce(Option<ScreenPart>) + 'static) -> Result<()> {
    begin(For::Picture, Box::new(done))
}

fn begin(what: For, done: Done) -> Result<()> {
    cancel_now();
    let Some(ui) = Ui::current() else {
        return Ok(());
    };
    let (screens, here) = screens()?;
    let kept = match &what {
        For::App(app) => remembered(app),
        For::Picture => None,
    };
    let kept = kept.and_then(|p| {
        let at = screens.iter().position(|s| s.name == p.screen)?;
        Some((at, screens[at].bounds(&what).take(region_of(&p))?))
    });
    let mut panes = Vec::new();
    for (i, screen) in screens.into_iter().enumerate() {
        panes.push(pane(&ui, i, screen, &what)?);
    }
    let open = Rc::new(Open {
        what,
        panes,
        done: Cell::new(Some(done)),
    });
    OPEN.with(|o| *o.borrow_mut() = Some(Rc::clone(&open)));
    let first = kept.map_or(here, |(at, _)| at);
    for pane in &open.panes {
        pane.window.show(false);
        pane.fades.opacity(0.0, None)?;
        pane.fades.opacity(1.0, Some(SNAP))?;
    }
    let pane = &open.panes[first];
    let made = pane.made.borrow().clone();
    if let Some(made) = made {
        if let Some((_, region)) = kept {
            made.picker.put(Some(region))?;
            stand(pane, &made);
        } else {
            made.hint.stand(&pane.window, Place::Centre);
        }
    }
    take_keys(pane);
    Ok(())
}

/// Whether the user is choosing now.
pub fn is_open() -> bool {
    OPEN.with(|o| o.borrow().is_some())
}

fn open_now() -> Option<Rc<Open>> {
    OPEN.with(|o| o.borrow().clone())
}

/// The windows, a screen each (tests).
pub fn windows() -> Vec<Window> {
    open_now().map_or_else(Vec::new, |o| {
        o.panes.iter().map(|p| p.window.clone()).collect()
    })
}

/// What screen `i` shows, for assistive technology (tests).
pub fn snapshot(i: usize) -> Option<Snapshot> {
    open_now()?.panes.get(i)?.view.snapshot()
}

/// Where the part is chosen on screen `i` (tests).
pub fn picker(i: usize) -> Option<RegionPicker> {
    let open = open_now()?;
    let made = open.panes.get(i)?.made.borrow().clone();
    made.map(|m| m.picker)
}

/// What is chosen on screen `i` (tests).
pub fn chosen(i: usize) -> Option<Region> {
    picker(i)?.region()
}

fn region_of(p: &ScreenPart) -> Region {
    let side = |v: u32| i32::try_from(v).unwrap_or(0);
    Region::new(p.x, p.y, side(p.w), side(p.h))
}

/// `w` × `h`, which reads from the left in Arabic too, as Windows writes
/// it.
pub(crate) fn size_text(w: i32, h: i32) -> String {
    if is_arabic() {
        format!("\u{200E}{w} × {h}\u{200E}")
    } else {
        format!("{w} × {h}")
    }
}

fn says(r: Region) -> String {
    let n = |v: i32| v.to_string();
    trf(
        "{} by {} pixels, {} from the left and {} from the top",
        &[&n(r.w), &n(r.h), &n(r.x), &n(r.y)],
    )
}

/// The window over `screen`, the `i`th.
fn pane(ui: &Rc<Ui>, i: usize, screen: Screen, what: &For) -> Result<Pane> {
    let theme = super::appearance::theme();
    let window = Window::island(ui, screen.rect, theme, screen.scale)?;
    window.set_title(tr("Choose a part of the screen"))?;
    window.on_message(WM_DISPLAYCHANGE, |_, _| later(cancel));
    let made: Rc<RefCell<Option<Made>>> = Rc::default();
    let (slot, bounds) = (Rc::clone(&made), screen.bounds(what));
    let what = what.clone();
    let build: vanta_ui::view::Build = Rc::new(move |b| {
        let new = build(b, i, bounds, &what)?;
        *slot.borrow_mut() = Some(new);
        Ok(())
    });
    let view = View::new(
        ui,
        &window,
        theme,
        super::direction(),
        super::menu::words(),
        build,
    )?;
    view.on_input(|_, event| {
        match event {
            Event::Key(_, chord) if chord.mods == Mods::NONE && chord.key == Key::ESCAPE => {
                later(cancel);
            }
            // Perhaps to another of these windows: seen once it has it.
            Event::Frame { active: false, .. } => later(cancel_if_left),
            _ => {}
        }
        Ok(())
    });
    let fades = Animated::new(ui.motion(), &window.root().cast()?)?;
    Ok(Pane {
        screen,
        window,
        view,
        made,
        fades,
    })
}

fn build(b: &mut Builder, i: usize, bounds: Bounds, what: &For) -> Result<Made> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let page = b.page();
    let picker =
        RegionPicker::new(&cx, b.tree(), tr("Part of the screen"), bounds)?.words(size_text, says);
    b.tree().append(page, picker.node());
    b.live(picker.clone());
    picker.on_hold(move |on| held(i, on));
    picker.on_change(move |_| moved(i));
    picker.on_take(move |_| later(take));

    // What to do, while nothing is drawn.
    let words = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[1])),
        Props::default(),
    );
    let title = Label::new(
        &cx,
        b.tree(),
        match what {
            For::App(_) => tr("Drag over the part to record"),
            For::Picture => tr("Drag over the part you want a picture of"),
        },
        Style::BODY_STRONG,
        TEXT_PRIMARY,
    );
    let more = Label::new(
        &cx,
        b.tree(),
        tr("Esc cancels. An arrow key starts from the middle."),
        Style::CAPTION,
        TEXT_SECONDARY,
    );
    let row = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[6]).align(Align::Center)),
        Props::default(),
    );
    let hint_cancel = Button::new(&cx, b.tree(), tr("Cancel"), Variant::Secondary)?;
    for (parent, child) in [
        (words, title.node()),
        (words, more.node()),
        (row, words),
        (row, hint_cancel.node()),
    ] {
        b.tree().append(parent, child);
    }
    let name = tr("Choose a part of the screen");
    let hint = Popover::free(&cx, &layer, b.tree(), row, name, HINT_PAD)?;
    // A drag may begin where it is.
    hint.let_through();
    b.floating(hint.clone());
    b.still(title);
    b.still(more);
    hint_cancel.on_invoke(|| later(cancel));
    b.live(hint_cancel);

    // What to do with the part drawn.
    let row = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2])),
        Props::default(),
    );
    let cancels = Button::new(&cx, b.tree(), tr("Cancel"), Variant::Secondary)?;
    let takes = Button::new(&cx, b.tree(), tr("Use this part"), Variant::Primary)?;
    b.tree().append(row, cancels.node());
    b.tree().append(row, takes.node());
    let bar = Popover::free(&cx, &layer, b.tree(), row, name, BAR_PAD)?;
    b.floating(bar.clone());
    cancels.on_invoke(|| later(cancel));
    takes.on_invoke(|| later(take));
    b.live(cancels);
    b.live(takes);
    let size = b
        .tree()
        .desired(bar.popup().frame(), Size::new(f32::INFINITY, f32::INFINITY));
    Ok(Made {
        picker,
        hint,
        bar,
        size,
    })
}

/// The buttons under the part drawn in `pane`.
fn stand(pane: &Pane, made: &Made) {
    if let Some(by) = made.picker.anchor(made.size) {
        made.bar.stand(&pane.window, Place::Centred(by));
    }
}

/// `pane` has the keyboard, and in it the part.
fn take_keys(pane: &Pane) {
    if !faked() {
        pane.window.take_foreground();
    }
    let node = pane.made.borrow().as_ref().map(|m| m.picker.node());
    pane.window.focus(node, Some(false));
}

/// A drag on screen `i` began or ended.
fn held(i: usize, on: bool) {
    let Some(open) = open_now() else {
        return;
    };
    for (k, pane) in open.panes.iter().enumerate() {
        let Some(made) = pane.made.borrow().clone() else {
            continue;
        };
        let done = if on {
            made.hint
                .close()
                .and_then(|()| made.bar.close())
                .and_then(|()| {
                    // There is one part, on one screen.
                    if k == i {
                        take_keys(pane);
                        Ok(())
                    } else {
                        made.picker.put(None)
                    }
                })
        } else {
            if k == i {
                if made.picker.region().is_some() {
                    if matches!(open.what, For::Picture) {
                        later(take);
                        return;
                    }
                    stand(pane, &made);
                } else {
                    made.hint.stand(&pane.window, Place::Centre);
                }
            }
            Ok(())
        };
        if let Err(e) = done {
            crate::log::error("capture", &e);
        }
    }
}

/// The keyboard moved the part on screen `i`: its buttons go with it.
fn moved(i: usize) {
    let Some(open) = open_now() else {
        return;
    };
    let Some(pane) = open.panes.get(i) else {
        return;
    };
    let made = pane.made.borrow().clone();
    if let Some(made) = made.filter(|m| !m.picker.held()) {
        if let Err(e) = made.hint.close() {
            crate::log::error("capture", &e);
        }
        stand(pane, &made);
    }
}

/// `f` once the input being handled is done.
fn later(f: fn()) {
    if let Some(poster) = Ui::current().and_then(|ui| ui.poster().ok()) {
        poster.post(f);
    }
}

/// Uses what is drawn: kept for its app, and told to who asked.
fn take() {
    let Some(open) = open_now() else {
        return;
    };
    let part = open.panes.iter().find_map(|p| {
        let r = p.made.borrow().as_ref()?.picker.region()?;
        Some(ScreenPart {
            screen: p.screen.name.clone(),
            x: r.x,
            y: r.y,
            w: r.w as u32,
            h: r.h as u32,
        })
    });
    if let Some(part) = part {
        if let For::App(app) = &open.what {
            remember(app, &part);
        }
        leave(Some(part));
    }
}

/// Goes without a choice; what was kept stays.
pub fn cancel() {
    leave(None);
}

/// Another program came to the front.
fn cancel_if_left() {
    // SAFETY: a plain query.
    let front = unsafe { GetForegroundWindow() };
    if !windows().iter().any(|w| w.hwnd() == Some(front)) {
        cancel();
    }
}

/// The windows fade, go, and `part` is told.
fn leave(part: Option<ScreenPart>) {
    let Some(open) = OPEN.with(|o| o.borrow_mut().take()) else {
        return;
    };
    for pane in &open.panes {
        if let Err(e) = pane.fades.opacity(0.0, Some(SNAP.scaled(LEAVE_SHARE))) {
            crate::log::error("capture", &e);
        }
    }
    let Some(last) = open.panes.last() else {
        return;
    };
    let gone = Rc::clone(&open);
    last.fades.when_still(move || gone.finish(part));
}

/// Goes at once, for another choice that begins.
fn cancel_now() {
    if let Some(open) = OPEN.with(|o| o.borrow_mut().take()) {
        open.finish(None);
    }
}

impl Open {
    fn finish(&self, part: Option<ScreenPart>) {
        for pane in &self.panes {
            pane.window.close();
        }
        if let Some(done) = self.done.take() {
            done(part);
        }
        // Begun by its shortcut, the UI was made for it alone.
        if let Some(app) = super::App::running() {
            app.gone();
        }
    }
}
