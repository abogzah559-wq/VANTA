//! What is seen of the installer: a window of one size, all of it a stage.
//! In its upper half VANTA's mark on frosted glass, lights behind it; under
//! the mark the words of where it is ([`Face`]), and its buttons at the
//! foot. The stage stays as the faces follow each other, only the words and
//! the buttons are made again; the ring round the mark fills as the work
//! goes on, and stops, in another colour, where the work stopped.
//!
//! The work runs on a thread of its own ([`Work`], stand-ins in tests): its
//! steps and its end come back to this one.

use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use vanta::home::menu::{mark, words};
use vanta::home::{appearance, direction};
use vanta::i18n::{is_arabic, set_language, tr, trf};
use vanta_core::files::PROGRAM;
use vanta_ui::glass::{self, Backdrop, Kind as GlassKind, Material};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::micro::Magnetic;
use vanta_ui::motion::{Animated, GENTLE};
use vanta_ui::scene::Scene;
use vanta_ui::surface::ui_color;
use vanta_ui::text::Style;
use vanta_ui::tokens::title_bar::HEIGHT;
use vanta_ui::tokens::{
    radius, space, Color, Theme, Token, ACCENT_PRESETS, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY,
};
use vanta_ui::ui::Ui;
use vanta_ui::view::{Build, Builder, View};
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::progress::ProgressRing;
use vanta_ui::widgets::slide::SlideConfirm;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::status::{Banner, Tone};
use vanta_ui::widgets::titlebar::{TitleBar, Words};
use vanta_ui::widgets::{Context, Drawing, Widget};
use vanta_ui::window::{Window, WindowOptions};
use windows::core::{Interface, Result};
use windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE;
use windows::UI::Composition::{CompositionBrush, ContainerVisual, SpriteVisual};
use windows_numerics::{Vector2, Vector3};

use crate::args::Args;
use crate::flow::{self, Installed, Removed};
use crate::install::{left_out, removal, steps, Failure, Note, Step, FAULT, NOT_OURS, NO_ROOM};
use crate::options::{self, Found, Options};
use crate::payload::Payload;
use crate::places::IN_USE;
use crate::{launch, note, sheet};

/// The window's client area, DIPs.
const WINDOW: (f32, f32) = (720.0, 540.0);
/// The room at the window's top the mark stands in the middle of.
const HEAD: f32 = 268.0;
/// The column of words under the mark, across.
const WORDS: f32 = 520.0;
/// The glass under the mark, the mark on it, and the ring round both.
const PLATE: f32 = 112.0;
const MARK: f32 = 60.0;
const RING: f32 = 148.0;
/// A light behind the glass, across.
const LIGHT: f32 = 420.0;

/// The parts that are made again by themselves.
const BODY: usize = 0;
const PROGRESS: usize = 1;
pub(crate) const SHEET: usize = 2;

/// Told of each step as it begins.
type Say<'a> = &'a mut dyn FnMut(Step);

/// What the window's buttons do to the PC.
#[derive(Clone, Copy)]
pub struct Work {
    pub install: fn(&Options, Option<&Found>, Say) -> Installed,
    /// Whether Windows is put back, and whether the settings are kept.
    pub uninstall: fn(&Found, bool, bool, Say) -> Removed,
    /// Starts VANTA in a folder.
    pub open: fn(&Path, &[&str]) -> bool,
    pub copy: fn(&str) -> bool,
}

impl Work {
    /// What it is outside tests.
    pub fn real() -> Work {
        Work {
            install: flow::install,
            uninstall: flow::uninstall,
            open: |dir, args| launch::start(&dir.join(PROGRAM), args),
            copy: vanta::widgets::clipboard::copy_text,
        }
    }
}

/// What the installer goes about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Install,
    Update,
    Remove,
}

/// Where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Face {
    /// What it will do, and the button that does it.
    Welcome,
    /// It works; before its first step Windows asks for permission.
    Working(Doing),
    Done(Vec<Note>),
    Failed(Failure),
    /// Before VANTA is taken off: what happens to Windows and the settings.
    Ask,
    /// It is off; with what did not go.
    Removed(Vec<Note>, Vec<String>),
    /// Taking it off did not start.
    Stays(String),
    /// Nothing can be done: this program is not whole, or VANTA is not here.
    Nothing(&'static str, &'static str),
}

/// What it starts from.
pub struct Start {
    pub args: Args,
    pub found: Option<Found>,
    pub options: Options,
    /// The version it carries, and the bytes that is on a drive; or why it
    /// has none.
    pub carries: std::result::Result<(String, u64), String>,
}

impl Start {
    /// This program on this PC.
    pub fn here(args: &Args) -> Start {
        let found = options::found(args.dir.as_deref());
        let options = args.options(found.as_ref());
        let carries = if args.uninstall {
            Ok((String::new(), 0))
        } else {
            Payload::open().map(|mut p| {
                let size = p.size(&options);
                (p.version(), size)
            })
        };
        Start {
            args: args.clone(),
            found,
            options,
            carries,
        }
    }

    fn face(&self) -> Face {
        if self.args.uninstall {
            return match self.found {
                Some(_) => Face::Ask,
                None => Face::Nothing("VANTA is not on this PC", "There is nothing to remove."),
            };
        }
        match &self.carries {
            Ok(_) => Face::Welcome,
            Err(e) => {
                note("the files it carries", e);
                Face::Nothing(
                    "This installer is not complete",
                    "Some of its files are missing. Download it again.",
                )
            }
        }
    }
}

/// Everything the window's parts share.
pub(crate) struct Made {
    work: Work,
    args: Args,
    pub(crate) found: Option<Found>,
    version: String,
    pub(crate) size: u64,
    pub(crate) options: RefCell<Options>,
    face: RefCell<Face>,
    /// Said under the words: Windows was not given permission.
    declined: Cell<bool>,
    windows_back: Cell<bool>,
    keep: Cell<bool>,
    /// The steps of the work that runs, and what shows them.
    steps: RefCell<Vec<Step>>,
    at: Cell<Option<Step>>,
    bar: RefCell<Option<TitleBar>>,
    ring: RefCell<Option<ProgressRing>>,
    says: RefCell<Option<Value>>,
    /// Where the parts go.
    body: Cell<Option<NodeId>>,
    round: Cell<Option<NodeId>>,
    /// What has the keyboard on the face that shows.
    first: Cell<Option<NodeId>>,
    /// The mark came once: made again, it stands.
    came: Cell<bool>,
}

/// The window, while it is there.
pub struct Open {
    pub(crate) window: Window,
    pub(crate) view: View,
    pub(crate) made: Rc<Made>,
}

impl Open {
    pub fn window(&self) -> &Window {
        &self.window
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn face(&self) -> Face {
        self.made.face.borrow().clone()
    }

    pub fn options(&self) -> Options {
        self.made.options.borrow().clone()
    }
}

thread_local! {
    static OPEN: RefCell<Option<Rc<Open>>> = const { RefCell::new(None) };
}

/// The window that is open.
pub fn current() -> Option<Rc<Open>> {
    OPEN.with(|o| o.borrow().clone())
}

/// Shows the installer until it is closed.
pub fn run(args: &Args) -> Result<()> {
    let Some(_alone) = launch::alone() else {
        // The one that is open is what was asked for.
        launch::to_the_front(&[tr("VANTA Setup"), tr("Remove VANTA")]);
        return Ok(());
    };
    let ui = Ui::new()?;
    ui.on_error(Box::new(|e| note("the window", e)));
    let update = args.update && !args.uninstall;
    let open = open(
        &ui,
        Start::here(args),
        Work::real(),
        appearance::theme(),
        None,
    )?;
    open.window.show(true);
    if update && open.face() == Face::Welcome {
        begin(Doing::Update);
    }
    drop(open);
    let ran = ui.run();
    close();
    ran
}

/// Makes the window, hidden (at `position` when given).
pub fn open(
    ui: &Rc<Ui>,
    start: Start,
    work: Work,
    theme: Theme,
    position: Option<(i32, i32)>,
) -> Result<Rc<Open>> {
    let window = Window::new(
        ui,
        &WindowOptions {
            title: title(start.args.uninstall),
            size: WINDOW,
            theme,
            title_bar: Some(HEIGHT),
            position,
            fixed: true,
            hidden: true,
            ..WindowOptions::default()
        },
    )?;
    let face = start.face();
    let (version, size) = start.carries.unwrap_or_default();
    let made = Rc::new(Made {
        work,
        args: start.args,
        found: start.found,
        version,
        size,
        options: RefCell::new(start.options),
        face: RefCell::new(face),
        declined: Cell::new(false),
        windows_back: Cell::new(true),
        keep: Cell::new(true),
        steps: RefCell::default(),
        at: Cell::new(None),
        bar: RefCell::default(),
        ring: RefCell::default(),
        says: RefCell::default(),
        body: Cell::new(None),
        round: Cell::new(None),
        first: Cell::new(None),
        came: Cell::new(false),
    });
    let build: Build = {
        let made = Rc::clone(&made);
        Rc::new(move |b| build(b, &made))
    };
    let view = View::new(ui, &window, theme, direction(), words(), build)?;
    let later = Rc::clone(ui);
    window.on_close(move || {
        // Nothing is left half done.
        if !current().is_some_and(|o| matches!(o.face(), Face::Working(_))) {
            let quits = Rc::clone(&later);
            let _ = later.after(Duration::ZERO, move || quits.quit());
        }
        false
    });
    let looks = Rc::clone(ui);
    window.on_message(WM_SETTINGCHANGE, move |_, _| {
        let _ = looks.after(Duration::ZERO, || {
            if let Some(open) = current() {
                let theme = appearance::theme();
                if theme != open.view.theme() {
                    restyle(&open, theme);
                }
            }
        });
    });
    let open = Rc::new(Open { window, view, made });
    OPEN.with(|o| *o.borrow_mut() = Some(Rc::clone(&open)));
    focus_first(&open);
    Ok(open)
}

/// Closes it: nothing of it is left.
pub fn close() {
    if let Some(open) = OPEN.with(|o| o.borrow_mut().take()) {
        open.window.close();
    }
}

fn title(uninstall: bool) -> &'static str {
    if uninstall {
        tr("Remove VANTA")
    } else {
        tr("VANTA Setup")
    }
}

/// Runs `f` with the window once what is being handled is done: a part is
/// not made again under the button that asked for it.
pub(crate) fn later(f: impl FnOnce(&Rc<Open>) -> Result<()> + 'static) {
    let Some(open) = current() else {
        return;
    };
    let asked = open.view.ui().after(Duration::ZERO, move || {
        if let Some(open) = current() {
            report(f(&open));
        }
    });
    report(asked);
}

pub(crate) fn report(done: Result<()>) {
    if let Err(e) = done {
        note("the window", &e);
    }
}

/// Built again in another theme or language.
fn restyle(open: &Rc<Open>, theme: Theme) {
    report(open.window.set_title(title(open.made.args.uninstall)));
    report(open.view.restyle(theme, direction(), words()));
    focus_first(open);
}

/// Goes to `face`.
fn go(face: Face) {
    later(move |open| {
        *open.made.face.borrow_mut() = face;
        remake(open)
    });
}

/// The words and the buttons, and the ring, as the face has them now.
fn remake(open: &Rc<Open>) -> Result<()> {
    let made = Rc::clone(&open.made);
    if let Some(bar) = made.bar.borrow().as_ref() {
        bar.set_closes(closes_now(&made))?;
    }
    open.view.part(BODY, move |b| body(b, &made, true))?;
    if shows_ring(&open.made.face.borrow()) {
        let made = Rc::clone(&open.made);
        open.view.part(PROGRESS, move |b| ring(b, &made))?;
    } else {
        open.made.ring.take();
        open.view.drop_part(PROGRESS)?;
    }
    focus_first(open);
    Ok(())
}

/// The keyboard starts at what the face is about; its ring shows once a key
/// is pressed.
fn focus_first(open: &Open) {
    if let Some(node) = open.made.first.get() {
        open.window.focus(Some(node), Some(false));
    }
}

/// Nothing is left half done: not while it works.
fn closes_now(made: &Made) -> bool {
    !matches!(*made.face.borrow(), Face::Working(_))
}

fn shows_ring(face: &Face) -> bool {
    matches!(
        face,
        Face::Working(_) | Face::Done(_) | Face::Failed(_) | Face::Stays(_)
    )
}

/// It stopped before its end.
fn stopped(face: &Face) -> bool {
    matches!(face, Face::Failed(_) | Face::Stays(_))
}

/// Starts the work on a thread of its own.
fn begin(doing: Doing) {
    let Some(open) = current() else {
        return;
    };
    let made = &open.made;
    // Pressed twice: one is enough.
    if matches!(*made.face.borrow(), Face::Working(_)) {
        return;
    }
    made.declined.set(false);
    made.at.set(None);
    *made.steps.borrow_mut() = match doing {
        Doing::Remove => removal(made.windows_back.get()),
        _ => steps(&made.options.borrow()),
    };
    let before = made.face.replace(Face::Working(doing));
    later(remake);
    let poster = match open.view.ui().poster() {
        Ok(p) => p,
        Err(e) => {
            note("starting", &e);
            return go(before);
        }
    };
    let (work, o, found) = (made.work, made.options.borrow().clone(), made.found.clone());
    let (windows_back, keep) = (made.windows_back.get(), made.keep.get());
    let started = std::thread::Builder::new()
        .name("vanta-setup-work".into())
        .spawn(move || {
            let last = Cell::new(Step::Stop);
            let say = &mut |step: Step| {
                last.set(step);
                poster.post(move || stepped(step));
            };
            // Whatever goes wrong, the window hears of an end: until then
            // it cannot be closed.
            match (doing, found) {
                (Doing::Remove, Some(found)) => {
                    let work = || (work.uninstall)(&found, windows_back, keep, say);
                    let ended = catch_unwind(AssertUnwindSafe(work))
                        .unwrap_or_else(|_| Removed::Failed(FAULT.to_owned()));
                    poster.post(move || removed(ended));
                }
                (Doing::Remove, None) => {}
                (_, found) => {
                    let work = || (work.install)(&o, found.as_ref(), say);
                    let ended = catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
                        Installed::Failed(Failure {
                            step: last.get(),
                            why: FAULT.to_owned(),
                            back: Vec::new(),
                            left: Vec::new(),
                        })
                    });
                    poster.post(move || installed(ended));
                }
            }
        });
    if let Err(e) = started {
        note("starting", &e);
        go(before);
    }
}

/// The work came to `step`.
fn stepped(step: Step) {
    let Some(open) = current() else {
        return;
    };
    open.made.at.set(Some(step));
    if let Some(says) = open.made.says.borrow().as_ref() {
        report(says.set_text(&doing_now(&open.made)));
    }
    let ring = open.made.ring.borrow();
    if let Some(ring) = ring.as_ref() {
        report(ring.set_value(share(&open.made)));
    }
}

/// How much of the work is done; none before Windows gave its permission.
fn share(made: &Made) -> Option<f64> {
    if matches!(*made.face.borrow(), Face::Done(_)) {
        return Some(1.0);
    }
    let steps = made.steps.borrow();
    let at = match steps.iter().position(|s| Some(*s) == made.at.get()) {
        // Stopped before its first step: where that would have been.
        None if stopped(&made.face.borrow()) => 0,
        at => at?,
    };
    // Never empty: the first step shows that it began.
    Some((at as f64 + 0.5) / steps.len().max(1) as f64)
}

fn doing_now(made: &Made) -> String {
    let needs_rights = match *made.face.borrow() {
        Face::Working(Doing::Remove) => made.found.as_ref().is_some_and(|f| f.everyone),
        _ => made.options.borrow().everyone,
    };
    match made.at.get() {
        Some(step) => tr(step.label()).to_owned(),
        None if needs_rights => tr("Waiting for your permission in Windows' window…").to_owned(),
        None => tr("Starting…").to_owned(),
    }
}

fn installed(ended: Installed) {
    let Some(open) = current() else {
        return;
    };
    let update = open.made.args.update;
    match ended {
        Installed::Done(_) if update => {
            let dir = open.made.options.borrow().dir.clone();
            let from = open.made.found.as_ref().map_or("", |f| f.version.as_str());
            let said = format!("{}{from}", vanta::home::updates::JUST_UPDATED);
            (open.made.work.open)(&dir, &[&said]);
            open.view.ui().quit();
        }
        // VANTA runs on as it was: it was not closed yet.
        Installed::Declined if update => open.view.ui().quit(),
        Installed::Done(notes) => go(Face::Done(notes)),
        Installed::Declined => {
            open.made.declined.set(true);
            go(Face::Welcome);
        }
        Installed::Failed(f) => {
            note("installing", &format!("{:?}: {}", f.step, f.why));
            go(Face::Failed(f));
        }
    }
}

fn removed(ended: Removed) {
    let Some(open) = current() else {
        return;
    };
    match ended {
        Removed::Done(notes, left) => go(Face::Removed(notes, left)),
        Removed::Declined => {
            open.made.declined.set(true);
            go(Face::Ask);
        }
        Removed::Failed(why) => {
            note("removing", &why);
            go(Face::Stays(why));
        }
    }
}

// The window's parts.

fn build(b: &mut Builder, made: &Rc<Made>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let words = Words {
        title: "",
        minimize: tr("Minimise"),
        maximize: "",
        restore: "",
        close: tr("Close"),
    };
    let bar = TitleBar::fixed(&cx, b.tree(), &words)?;
    bar.set_name(title(made.args.uninstall));
    let (top, node) = (b.top(), bar.node());
    b.tree().append(top, node);
    bar.use_tips(b.tips())?;
    bar.set_closes(closes_now(made))?;
    *made.bar.borrow_mut() = Some(bar.clone());

    let fill = Props::aligned(Align::Stretch, Align::Stretch);
    let column = b
        .tree()
        .add(Kind::Stack(Stack::column().align(Align::Stretch)), fill);
    // The stage is behind everything, under the title bar too.
    let stage = PreviewStage::new(&cx, b.tree(), "VANTA")?
        .rounded(0.0)?
        .filling(b.tree());
    let page = b.page();
    let whole = b.tree().add(Kind::Overlay, fill);
    b.tree().append(page, whole);
    b.tree().append(whole, stage.node());
    b.tree().append(whole, column);
    b.keep(hero(&cx, &stage, !made.came.replace(true))?);
    b.live(stage);
    b.live(bar);
    let across = b.tree().add(
        Kind::Overlay,
        Props {
            min: Size::new(0.0, HEAD),
            max: Size::new(f32::INFINITY, HEAD),
            ..Props::default()
        },
    );
    b.tree().append(column, across);
    let round = b
        .tree()
        .add(Kind::Overlay, Props::aligned(Align::Center, Align::Center));
    b.tree().append(across, round);
    made.round.set(Some(round));

    let under = b.tree().add(
        Kind::Overlay,
        Props {
            flex: 1.0,
            ..Props::default()
        },
    );
    b.tree().append(column, under);
    made.body.set(Some(under));
    if shows_ring(&made.face.borrow()) {
        b.part(PROGRESS, |b| ring(b, made))?;
    }
    b.part(BODY, |b| body(b, made, false))
}

/// The mark on its glass, and the lights behind it.
struct Hero {
    _glass: glass::Plate,
    _mark: Drawing,
    _comes: Animated,
    pull: RefCell<Option<Magnetic>>,
    /// The stage's width.
    across: Cell<f32>,
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

/// Puts the mark in `stage`; it `comes` the first time.
fn hero(cx: &Rc<Context>, stage: &PreviewStage, comes: bool) -> Result<Rc<Hero>> {
    let c = cx.ui.compositor();
    let lights: Vec<SpriteVisual> = [(cx.accent, 0.55), (ACCENT_PRESETS[1], 0.40)]
        .into_iter()
        .map(|(colour, strong)| {
            let brush = light(cx, colour.with_alpha(strong))?;
            cx.sprite(stage.content(), &brush, (LIGHT, LIGHT))
        })
        .collect::<Result<_>>()?;
    let holder = c.CreateContainerVisual()?;
    holder.SetSize(Vector2 { X: PLATE, Y: PLATE })?;
    stage.content().Children()?.InsertAtTop(&holder)?;
    let inner: ContainerVisual = cx.container(&holder)?;
    inner.SetCenterPoint(v3(PLATE / 2.0, PLATE / 2.0))?;
    let plate = glass::Plate::new(
        &cx.ui,
        Material::new(GlassKind::Frosted),
        Backdrop::Window,
        radius::XL,
        cx.theme,
        cx.scale,
    )?;
    plate.set_size(&cx.ui, PLATE, PLATE)?;
    inner.Children()?.InsertAtTop(plate.visual())?;
    let eagle = Drawing::new(
        cx,
        plate.content(),
        (MARK, MARK),
        mark(cx.colour(TEXT_PRIMARY))?,
    )?;
    let room = (PLATE - MARK) / 2.0;
    eagle.visual().SetOffset(v3(room, room))?;
    if comes {
        inner.SetOpacity(0.0)?;
        inner.SetScale(Vector3 {
            X: 0.9,
            Y: 0.9,
            Z: 1.0,
        })?;
    }
    let moves = Animated::new(cx.motion(), &inner.cast()?)?;
    if comes {
        moves.opacity(1.0, Some(GENTLE))?;
        let whole = Vector3 {
            X: 1.0,
            Y: 1.0,
            Z: 1.0,
        };
        moves.scale(whole, Some(GENTLE))?;
    }
    let hero = Rc::new(Hero {
        _glass: plate,
        _mark: eagle,
        _comes: moves,
        pull: RefCell::default(),
        across: Cell::default(),
    });
    let (weak, motion) = (Rc::downgrade(&hero), Rc::clone(cx.motion()));
    let holder: windows::UI::Composition::Visual = holder.cast()?;
    stage.on_size(move |(w, _)| {
        // Either side of the mark, one higher than the other.
        for (light, (dx, dy)) in lights.iter().zip([(-130.0, 0.0), (130.0, 70.0)]) {
            let at = v3((w - LIGHT) / 2.0 + dx, (HEAD - LIGHT) / 2.0 + dy);
            report(light.SetOffset(at));
        }
        let rest = v3((w - PLATE) / 2.0, (HEAD - PLATE) / 2.0);
        let size = Vector2 { X: PLATE, Y: PLATE };
        if let Some(hero) = weak.upgrade() {
            hero.across.set(w);
            match Magnetic::new(&motion, &holder, rest, size) {
                Ok(m) => *hero.pull.borrow_mut() = Some(m),
                Err(e) => note("the window", &e),
            }
        }
    });
    let weak = Rc::downgrade(&hero);
    stage.on_pointer(move |at| {
        let Some(hero) = weak.upgrade() else {
            return;
        };
        let pull = hero.pull.borrow();
        let Some(pull) = pull.as_ref() else {
            return;
        };
        let w = hero.across.get();
        report(match at {
            Some((x, y)) => pull.pull((x - (w - PLATE) / 2.0, y - (HEAD - PLATE) / 2.0)),
            None => pull.release(),
        });
    });
    Ok(hero)
}

/// A light of `colour`, gone at its edge.
fn light(cx: &Context, colour: Color) -> Result<CompositionBrush> {
    let c = cx.ui.compositor();
    let brush = c.CreateRadialGradientBrush()?;
    for (at, colour) in [(0.0, colour), (1.0, colour.with_alpha(0.0))] {
        let stop = c.CreateColorGradientStopWithOffsetAndColor(at, ui_color(colour))?;
        brush.ColorStops()?.Append(&stop)?;
    }
    brush.cast()
}

fn ring(b: &mut Builder, made: &Rc<Made>) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let mut ring = ProgressRing::new(&cx, b.tree(), tr("Progress"), RING, share(made))?;
    if stopped(&made.face.borrow()) {
        ring = ring.failed();
    }
    let node = ring.node();
    if let Some(round) = made.round.get() {
        b.tree().append(round, node);
    }
    *made.ring.borrow_mut() = Some(ring.clone());
    b.still(ring);
    Ok(node)
}

/// What a face holds: it comes as a page of the settings does.
struct Rise {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    holds: ContainerVisual,
    comes: bool,
    moves: RefCell<Option<Animated>>,
}

impl Widget for Rise {
    fn node(&self) -> NodeId {
        self.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        scene.show_holding(tree, self.node, &self.root, &self.holds)?;
        let moves = Animated::new(self.cx.motion(), &self.holds.cast()?)?;
        if self.comes {
            moves.page_in()?;
        }
        *self.moves.borrow_mut() = Some(moves);
        Ok(())
    }

    fn place(&self, _tree: &Tree) -> Result<()> {
        Ok(())
    }
}

/// What is under the mark: words, and a row of buttons at the foot.
struct Body {
    words: NodeId,
    foot: NodeId,
}

fn body(b: &mut Builder, made: &Rc<Made>, comes: bool) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let gutter = space::PAGE_GUTTER;
    let tree = b.tree();
    let node = tree.add(
        Kind::Padding(Insets {
            start: gutter,
            top: space::SCALE[6],
            end: gutter,
            bottom: space::SCALE[6],
        }),
        Props::aligned(Align::Stretch, Align::Stretch),
    );
    let column = tree.add(
        Kind::Stack(Stack::column().align(Align::Stretch)),
        Props::aligned(Align::Stretch, Align::Stretch),
    );
    let words = tree.add(
        Kind::Stack(Stack::column().gap(space::SCALE[2]).align(Align::Stretch)),
        Props {
            min: Size::new(WORDS, 0.0),
            max: Size::new(WORDS, f32::INFINITY),
            flex: 1.0,
            align: Some((Align::Center, Align::Stretch)),
            ..Props::default()
        },
    );
    let foot = tree.add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    tree.append(node, column);
    tree.append(column, words);
    tree.append(column, foot);
    if let Some(under) = made.body.get() {
        tree.append(under, node);
    }
    let c = cx.ui.compositor();
    let (root, holds) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?);
    root.Children()?.InsertAtTop(&holds)?;
    b.still(Rise {
        node,
        root,
        holds,
        comes,
        moves: RefCell::default(),
        cx,
    });
    made.first.set(None);
    made.says.take();
    let at = Body { words, foot };
    let face = made.face.borrow().clone();
    match face {
        Face::Welcome => welcome(b, made, &at)?,
        Face::Working(doing) => working(b, made, &at, doing)?,
        Face::Done(notes) => done(b, made, &at, &notes)?,
        Face::Failed(f) => failed(b, made, &at, &f)?,
        Face::Ask => ask(b, made, &at)?,
        Face::Removed(notes, left) => gone(b, made, &at, &notes, &left)?,
        Face::Stays(why) => {
            heading(b, &at, tr("VANTA was not removed"));
            // Half way through, more than nothing was changed.
            if why == FAULT {
                text(b, &at, &reason(&why), Style::BODY, TEXT_SECONDARY);
            } else {
                text(
                    b,
                    &at,
                    tr("Nothing was changed. Close this and try again."),
                    Style::BODY,
                    TEXT_SECONDARY,
                );
                text(b, &at, &why, Style::CAPTION, TEXT_SECONDARY);
            }
            closes(b, made, &at)?;
        }
        Face::Nothing(title, about) => {
            heading(b, &at, tr(title));
            text(b, &at, tr(about), Style::BODY, TEXT_SECONDARY);
            closes(b, made, &at)?;
        }
    }
    Ok(node)
}

fn heading(b: &mut Builder, at: &Body, words: &str) {
    let cx = Rc::clone(b.cx());
    let label = Label::new(&cx, b.tree(), words, Style::DISPLAY, TEXT_PRIMARY)
        .heading()
        .centred();
    b.tree().append(at.words, label.node());
    b.still(label);
}

fn text(b: &mut Builder, at: &Body, words: &str, style: Style, colour: Token) {
    let cx = Rc::clone(b.cx());
    let label = Label::new(&cx, b.tree(), words, style, colour).centred();
    b.tree().append(at.words, label.node());
    b.still(label);
}

/// Something to know, which stops nothing.
fn told(b: &mut Builder, at: &Body, words: &str) {
    let cx = Rc::clone(b.cx());
    let label =
        Label::new(&cx, b.tree(), words, Style::CAPTION, TEXT_SECONDARY).icon(b.tree(), Icon::Info);
    b.tree()
        .set_props(label.node(), Props::aligned(Align::Center, Align::Start));
    b.tree().append(at.words, label.node());
    b.still(label);
}

fn spacer(b: &mut Builder, at: NodeId) {
    let room = b
        .tree()
        .add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::flex(1.0));
    b.tree().append(at, room);
}

fn button(
    b: &mut Builder,
    at: NodeId,
    label: &str,
    variant: Variant,
    f: impl Fn() + 'static,
) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let button = Button::new(&cx, b.tree(), label, variant)?.large();
    button.on_invoke(f);
    let node = button.node();
    b.tree().append(at, node);
    b.live(button);
    Ok(node)
}

fn quit() {
    if let Some(open) = current() {
        open.view.ui().quit();
    }
}

/// The one button of a face that only says something.
fn closes(b: &mut Builder, made: &Rc<Made>, at: &Body) -> Result<()> {
    spacer(b, at.foot);
    let node = button(b, at.foot, tr("Close"), Variant::Primary, quit)?;
    made.first.set(Some(node));
    Ok(())
}

/// Windows was not given permission: nothing was done. `instead`: what can
/// be done without it.
fn declined(
    b: &mut Builder,
    made: &Rc<Made>,
    at: &Body,
    words: &str,
    instead: Option<(&str, fn())>,
) -> Result<()> {
    if !made.declined.get() {
        return Ok(());
    }
    let cx = Rc::clone(b.cx());
    let label = instead.map(|(label, _)| label);
    let banner = Banner::new(&cx, b.tree(), Tone::Info, words, label)?;
    if let (Some(button), Some((_, act))) = (banner.action(), instead) {
        button.on_invoke(act);
    }
    b.tree().append(at.words, banner.node());
    b.live(banner);
    Ok(())
}

/// Installed after all, without an administrator: what needs one is left
/// out, which the last page says.
fn only_me() {
    if let Some(open) = current() {
        open.made.options.borrow_mut().set_everyone(false);
    }
    begin(Doing::Install);
}

/// What the main button of the first face does and says.
fn intent(made: &Made) -> (Doing, &'static str) {
    match &made.found {
        None => (Doing::Install, "Install"),
        Some(f) if f.version == made.version => (Doing::Install, "Install again"),
        Some(_) => (Doing::Update, "Update"),
    }
}

/// The version, what it takes the place of, and its size.
fn facts(made: &Made) -> String {
    // Whole: a tenth of a megabyte is nobody's question here.
    let size = trf("{} MB", &[&made.size.div_ceil(1 << 20)]);
    match &made.found {
        Some(f) if !f.version.is_empty() && f.version != made.version => trf(
            "Version {}, in place of {} · {}",
            &[&made.version, &f.version, &size],
        ),
        _ => trf("Version {} · {}", &[&made.version, &size]),
    }
}

fn welcome(b: &mut Builder, made: &Rc<Made>, at: &Body) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let (doing, label) = intent(made);
    let (title, about) = match doing {
        Doing::Update => (
            "Update VANTA",
            "Your settings stay as they are. VANTA closes while it is updated.",
        ),
        _ => (
            "Welcome to VANTA",
            "Your taskbar, desktop, games and sound, the way you want them.",
        ),
    };
    heading(b, at, tr(title));
    text(b, at, tr(about), Style::BODY, TEXT_SECONDARY);
    text(b, at, &facts(made), Style::CAPTION, TEXT_TERTIARY);
    // One that is there stays for whom it is.
    let alone = made.found.is_none() && made.options.borrow().everyone;
    let instead: Option<(&str, fn())> = alone.then(|| (tr("Install for me only"), only_me as _));
    declined(
        b,
        made,
        at,
        tr("Windows was not given permission, so nothing was installed."),
        instead,
    )?;

    // Each language in its own words.
    let names = ["العربية", "English"];
    let chosen = usize::from(!is_arabic());
    let language = Segmented::new(&cx, b.tree(), tr("Language"), &names, chosen)?;
    language.on_change(|i| {
        let code = if i == 0 { "ar" } else { "en" };
        later(move |open| {
            set_language(code);
            code.clone_into(&mut open.made.options.borrow_mut().language);
            restyle(open, open.view.theme());
            Ok(())
        });
    });
    b.tree().append(at.foot, language.node());
    b.live(language);
    spacer(b, at.foot);
    button(b, at.foot, tr("Options"), Variant::Ghost, || {
        later(sheet::open);
    })?;
    let node = button(b, at.foot, tr(label), Variant::Primary, move || {
        begin(doing)
    })?;
    made.first.set(Some(node));
    Ok(())
}

fn working(b: &mut Builder, made: &Rc<Made>, at: &Body, doing: Doing) -> Result<()> {
    let cx = Rc::clone(b.cx());
    heading(
        b,
        at,
        tr(match doing {
            Doing::Install => "Installing VANTA",
            Doing::Update => "Updating VANTA",
            Doing::Remove => "Removing VANTA",
        }),
    );
    let says = Value::new(&cx, b.tree(), doing_now(made), Style::BODY, TEXT_SECONDARY)
        .status()
        .centred();
    b.tree().append(at.words, says.node());
    *made.says.borrow_mut() = Some(says.clone());
    b.still(says);
    text(
        b,
        at,
        tr("Keep this window open until it is done."),
        Style::CAPTION,
        TEXT_TERTIARY,
    );
    Ok(())
}

fn done(b: &mut Builder, made: &Rc<Made>, at: &Body, notes: &[Note]) -> Result<()> {
    heading(b, at, tr("VANTA is ready"));
    let about = if made.found.is_some() {
        "Your settings are as you left them."
    } else {
        "Open it to choose how it looks."
    };
    text(b, at, tr(about), Style::BODY, TEXT_SECONDARY);
    if left_out(&made.options.borrow()) {
        told(
            b,
            at,
            tr("Installed for you only, so without games' frame rate, the processor's temperature and the microphone: they need an administrator."),
        );
    }
    for n in notes {
        told(b, at, tr(n.label()));
    }
    spacer(b, at.foot);
    button(b, at.foot, tr("Close"), Variant::Ghost, quit)?;
    let node = button(b, at.foot, tr("Open VANTA"), Variant::Primary, || {
        if let Some(open) = current() {
            let dir = open.made.options.borrow().dir.clone();
            (open.made.work.open)(&dir, &[]);
            open.view.ui().quit();
        }
    })?;
    made.first.set(Some(node));
    Ok(())
}

/// The step's words without the dots that say it is running.
fn named(step: Step) -> &'static str {
    tr(step.label()).trim_end_matches('…')
}

/// `words` as part `i` of a list in a sentence: only the first keeps its
/// capital letter, and a name.
fn within(words: &str, i: usize) -> String {
    let mut all = words.chars();
    match (all.next(), all.clone().next()) {
        (Some(first), Some(then)) if i > 0 && then.is_lowercase() => {
            first.to_lowercase().chain(all).collect()
        }
        _ => words.to_owned(),
    }
}

/// A fault of the installer's own, not of the PC.
const WENT_WRONG: &str = "The installer itself went wrong. Close it and try again.";

/// Why it failed: Windows' own words, but for what the installer found
/// itself.
fn reason(why: &str) -> String {
    if why == FAULT {
        return tr(WENT_WRONG).to_owned();
    }
    if let Some(dir) = why.strip_suffix(NOT_OURS) {
        return trf(
            "{} has other files in it. Move them somewhere else, then try again.",
            &[&vanta::home::weather_pop::path_text(Path::new(dir))],
        );
    }
    if let Some(letter) = why.strip_suffix(NO_ROOM) {
        return trf(
            "Drive {} is too full. Make some room, then try again.",
            &[&letter],
        );
    }
    match why.strip_suffix(IN_USE) {
        Some(file) => trf(
            "{} is open in another program. Close it, then try again.",
            &[&file],
        ),
        None => why.to_owned(),
    }
}

fn failed(b: &mut Builder, made: &Rc<Made>, at: &Body, f: &Failure) -> Result<()> {
    let doing = intent(made).0;
    let updates = doing == Doing::Update || made.args.update;
    let title = if updates {
        "VANTA was not updated"
    } else {
        "VANTA was not installed"
    };
    heading(b, at, tr(title));
    let stopped = trf("It stopped at: {}.", &[&named(f.step)]);
    text(b, at, &stopped, Style::BODY, TEXT_SECONDARY);
    text(b, at, &reason(&f.why), Style::CAPTION, TEXT_SECONDARY);
    if !f.back.is_empty() {
        let back: Vec<String> = f
            .back
            .iter()
            .enumerate()
            .map(|(i, w)| within(tr(w.label()), i))
            .collect();
        told(
            b,
            at,
            &trf(
                "Put back as it was: {}.",
                &[&back.join(if is_arabic() { "، " } else { ", " })],
            ),
        );
    }
    for l in &f.left {
        told(b, at, &trf("Could not be put back: {}", &[l]));
    }
    let details = details(made, f);
    let cx = Rc::clone(b.cx());
    let copy = Button::new(&cx, b.tree(), tr("Copy details"), Variant::Secondary)?.large();
    let node = copy.node();
    b.tree().append(at.foot, node);
    let (said, work) = (copy.downgrade(), made.work);
    copy.on_invoke(move || {
        if let (true, Some(button)) = ((work.copy)(&details), said.upgrade()) {
            report(button.set_label(tr("Copied")));
        }
    });
    b.live(copy);
    spacer(b, at.foot);
    button(b, at.foot, tr("Close"), Variant::Ghost, quit)?;
    let node = button(b, at.foot, tr("Try again"), Variant::Primary, move || {
        begin(doing);
    })?;
    made.first.set(Some(node));
    Ok(())
}

/// What a report of the failure needs, in English as reports are.
fn details(made: &Made, f: &Failure) -> String {
    use std::fmt::Write;
    let o = made.options.borrow();
    let windows = vanta_health::integrity::read_build().unwrap_or_default();
    let mut all = format!(
        "VANTA {} setup, Windows {}.{} ({})\n",
        made.version, windows.build, windows.revision, windows.version
    );
    if let Some(found) = &made.found {
        let _ = writeln!(all, "In place of: {}", found.version);
    }
    let _ = writeln!(all, "For everyone: {}", o.everyone);
    let _ = writeln!(all, "Stopped at: {:?}", f.step);
    let _ = writeln!(all, "Why: {}", f.why);
    let _ = writeln!(all, "Put back: {:?}", f.back);
    for l in &f.left {
        let _ = writeln!(all, "Not put back: {l}");
    }
    // Neither the person's name nor their folders.
    vanta::report::Personal::from_env().redact(&all)
}

fn ask(b: &mut Builder, made: &Rc<Made>, at: &Body) -> Result<()> {
    let cx = Rc::clone(b.cx());
    heading(b, at, tr("Remove VANTA"));
    let switch = |b: &mut Builder,
                  icon: Icon,
                  title: &str,
                  caption: &str,
                  now: fn(&Made) -> &Cell<bool>|
     -> Result<(NodeId, SettingRow)> {
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(now(made).get());
        toggle.on_change(move |on| {
            if let Some(open) = current() {
                now(&open.made).set(on);
            }
        });
        let row = SettingRow::new(
            &cx,
            b.tree(),
            Some(icon),
            title,
            Some(caption),
            Trailing::Toggle(toggle.clone()),
        )?;
        Ok((toggle.node(), row))
    };
    let (node, windows) = switch(
        b,
        Icon::RotateCcw,
        tr("Put Windows back as it was"),
        tr("Undoes everything VANTA changed in Windows."),
        |m| &m.windows_back,
    )?;
    let (_, settings) = switch(
        b,
        Icon::Settings,
        tr("Keep my settings"),
        tr("For when you install VANTA again."),
        |m| &m.keep,
    )?;
    let group = SettingGroup::new(&cx, b.tree(), tr("Remove VANTA"), vec![windows, settings])?;
    let gap = b.tree().add(
        Kind::Padding(Insets {
            top: space::SCALE[2],
            ..Insets::all(0.0)
        }),
        Props::default(),
    );
    b.tree().append(gap, group.node());
    b.tree().append(at.words, gap);
    b.live(group);
    declined(
        b,
        made,
        at,
        tr("Windows was not given permission, so nothing was removed."),
        None,
    )?;
    button(b, at.foot, tr("Cancel"), Variant::Secondary, quit)?;
    spacer(b, at.foot);
    let slide = SlideConfirm::new(
        &cx,
        b.tree(),
        tr("Remove VANTA"),
        tr("Slide to remove"),
        tr("Confirmed"),
    )?;
    slide.on_confirm(|| begin(Doing::Remove));
    b.tree().append(at.foot, slide.node());
    b.live(slide);
    made.first.set(Some(node));
    Ok(())
}

fn gone(
    b: &mut Builder,
    made: &Rc<Made>,
    at: &Body,
    notes: &[Note],
    left: &[String],
) -> Result<()> {
    heading(b, at, tr("VANTA was removed"));
    let about = match (made.windows_back.get(), made.keep.get()) {
        (true, true) => "Windows is as it was. Your settings are kept for next time.",
        (true, false) => "Windows is as it was, and your settings are gone.",
        (false, true) => {
            "Windows keeps what VANTA changed in it. Your settings are kept for next time."
        }
        (false, false) => "Windows keeps what VANTA changed in it. Your settings are gone.",
    };
    text(b, at, tr(about), Style::BODY, TEXT_SECONDARY);
    let driver = made.found.as_ref().is_some_and(|f| f.driver) && vanta::driver::installed();
    if driver {
        told(
            b,
            at,
            tr("PawnIO, the temperature driver, stays: other programs may use it. You can remove it in Windows' list of apps."),
        );
    }
    for n in notes {
        told(b, at, tr(n.label()));
    }
    for l in left {
        told(b, at, &trf("Could not be removed: {}", &[l]));
    }
    closes(b, made, at)
}
