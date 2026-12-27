//! The calibration wizard (`07` P4): one screen's tests, one a step, over
//! that screen. Its test pattern fills the screen in exact pixels
//! ([`PatternWindow`]; in HDR, [`crate::hdr_cal`]'s picture) and a card at
//! its end side holds the stepper and, for each test, one sentence saying
//! what to look for, an example of right and of wrong drawn by code
//! ([`calibration_patterns::examples`]), the one control that changes
//! what the pattern shows on this screen, live, and what it changed so far
//! in plain numbers. "It looks right" goes on; "Still not right" says what
//! to change in the screen's own menu. A test the PC cannot change on this
//! screen says so instead of showing a slider.
//!
//! The last step keeps the result (a colour profile, or an HDR profile),
//! reads back what the screen and Windows report and says for each whether
//! it took, with Before and After switching the whole screen, the profile's
//! name and Undo. Closed before that, everything goes back as it was; so it
//! does when the screen changes under it ([`follow`]).
//!
//! The card is dark whatever the app's theme: a light one beside a black
//! test would change what the eye sees in it (as Windows' HDR Calibration
//! app is dark).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::access::Snapshot;
use vanta_ui::icon::Icon;
use vanta_ui::input::{Event, Key, Mods};
use vanta_ui::layout::{Align, Kind as LayoutKind, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, Theme, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::{Builder, View};
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::frame::Card;
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::status::{Badge, Banner, Tone};
use vanta_ui::widgets::wizard::{Wizard, WizardWords};
use vanta_ui::widgets::{Range, Widget};
use vanta_ui::{Ui, Window};
use windows::core::Result;
use windows::Win32::Foundation::RECT;

use crate::calibration::{
    self, changes, control, range, shown, Checked, Control, Kind, Test, Unit, Values,
};
use crate::calibration_device::{self as device, Proof, Screen};
use crate::calibration_patterns::{self as patterns, Area, Canvas};
use crate::i18n::{tr, trf};
use crate::pattern_window::PatternWindow;

/// Between the card and the screen's edges, DIP.
const MARGIN: f32 = space::SCALE[6];

/// The card's width: this share of the screen, within these, DIP.
const CARD_SHARE: f32 = 0.4;
const CARD_LEAST: f32 = 460.0;
const CARD_MOST: f32 = 680.0;

/// The card is never taller than this, DIP (centred on a taller screen).
const CARD_TALLEST: f32 = 760.0;

/// Between the two examples, DIP.
const EXAMPLE_GAP: f32 = space::SCALE[3];

thread_local! {
    /// The wizard open now (one at a time).
    static OPEN: RefCell<Option<Rc<Open>>> = RefCell::default();
    /// What the page does when it closes.
    static ON_CLOSED: RefCell<Option<Rc<dyn Fn()>>> = RefCell::default();
}

struct Open {
    screen: Screen,
    /// What the page calls it.
    name: String,
    kind: Kind,
    tests: Vec<Test>,
    start: Values,
    now: Cell<Values>,
    step: Cell<usize>,
    /// The steps whose "Still not right" was pressed.
    helping: RefCell<HashSet<usize>>,
    /// The summary shows Before.
    before: Cell<bool>,
    /// What keeping it came to: the profile's name or why not.
    kept: RefCell<Option<std::result::Result<String, String>>>,
    /// It was kept once, even if a step back made that void.
    was_kept: Cell<bool>,
    /// The screen's calibration from before, when it had one.
    outcome: Option<crate::screen_results::Outcome>,
    /// What the read-back found; none while it reads.
    proved: RefCell<Option<Vec<(Proof, Checked)>>>,
    pattern: Option<PatternWindow>,
    hdr: RefCell<Option<crate::hdr_cal::Window>>,
    /// The saturation the HDR profile in use gives all the screen shows, the
    /// test's picture too.
    saturated: Cell<f32>,
    window: Window,
    view: RefCell<Option<View>>,
    /// Where the pattern goes, the screen's pixels: beside the card.
    area: Area,
    /// The examples' size, DIP.
    example: (f32, f32),
    /// Each test's "what changed" line, as built.
    lines: RefCell<Vec<Option<Value>>>,
}

impl Open {
    fn last(&self) -> usize {
        self.tests.len()
    }

    fn test(&self) -> Option<Test> {
        self.tests.get(self.step.get()).copied()
    }

    /// The controls of the tests, in order.
    fn controls(&self) -> Vec<Control> {
        self.tests
            .iter()
            .filter_map(|t| control(*t, &self.screen.can))
            .collect()
    }
}

/// The page is told when the wizard closes (it shows the outcome).
pub fn on_closed(f: impl Fn() + 'static) {
    ON_CLOSED.with(|c| *c.borrow_mut() = Some(Rc::new(f)));
}

pub fn is_open() -> bool {
    OPEN.with(|o| o.borrow().is_some())
}

fn open_now() -> Option<Rc<Open>> {
    OPEN.with(|o| o.borrow().clone())
}

/// The card's window (tests).
pub fn window() -> Option<Window> {
    open_now().map(|o| o.window.clone())
}

/// What the card shows, for assistive technology (tests).
pub fn snapshot() -> Option<Snapshot> {
    open_now().and_then(|o| o.view.borrow().as_ref().and_then(View::snapshot))
}

/// What the pattern window shows (tests).
pub fn pattern() -> Option<Canvas> {
    open_now().and_then(|o| o.pattern.as_ref().and_then(PatternWindow::picture))
}

/// The step shown (tests).
pub fn step() -> Option<usize> {
    open_now().map(|o| o.step.get())
}

/// The values at the start and now (tests).
pub fn values() -> Option<(Values, Values)> {
    open_now().map(|o| (o.start, o.now.get()))
}

/// A test's name on the stepper.
pub fn test_name(test: Test) -> &'static str {
    match test {
        Test::BlackLevel | Test::HdrBlack => "Black",
        Test::WhiteSaturation => "White",
        Test::Gamma => "Gamma",
        Test::Contrast => "Contrast",
        Test::Sharpness => "Sharpness",
        Test::Banding => "Gradients",
        Test::Temperature => "Colour",
        Test::HdrPeak => "Peak",
        Test::HdrFull => "Full screen",
        Test::HdrSaturation => "Saturation",
    }
}

/// What to look for, one sentence.
pub fn sentence(test: Test) -> &'static str {
    match test {
        Test::BlackLevel => {
            "Square 1 should only just show against the black, and each square should be a little lighter than the one before."
        }
        Test::WhiteSaturation => {
            "Square 1 should only just show against the white, and each square should be a little darker than the one before."
        }
        Test::Gamma => "From a step back, the patch marked 2.2 should melt into the lines around it.",
        Test::Contrast => "Every step of each bar should differ from the next, from the darkest to the lightest.",
        Test::Sharpness => "Lines and edges should look crisp, with no light or dark outline round them.",
        Test::Banding => "Each bar should fade smoothly, with no steps or stripes.",
        Test::Temperature => "The greys should look neutral: neither blue nor yellow.",
        Test::HdrBlack => "The squares should only just disappear into the black.",
        Test::HdrPeak => "The pattern in the middle should only just disappear into the white.",
        Test::HdrFull => "With the whole screen bright, the pattern should only just disappear.",
        Test::HdrSaturation => "The colours should look rich but natural, not glowing.",
    }
}

/// What to change in the screen's own menu when the PC cannot set it right.
pub fn screen_menu(test: Test) -> &'static str {
    match test {
        Test::BlackLevel => {
            "In the screen's own menu (its buttons), raise Brightness or Black level until the first squares show, and turn off Dynamic contrast."
        }
        Test::WhiteSaturation => {
            "In the screen's own menu, lower Contrast until the last squares show against the white."
        }
        Test::Gamma => "In the screen's own menu, choose Gamma 2.2 or its sRGB mode, then look again.",
        Test::Contrast => {
            "In the screen's own menu, choose the Standard or sRGB picture mode and turn off Dynamic contrast."
        }
        Test::Sharpness => "In the screen's own menu, lower Sharpness until the outlines go.",
        Test::Banding => {
            "Use the screen's own resolution, set 8-bit colour or more in the graphics driver, and turn off colour enhancement in the screen's menu."
        }
        Test::Temperature => "In the screen's own menu, choose the colour temperature 6500 K, Warm or sRGB.",
        Test::HdrBlack | Test::HdrPeak | Test::HdrFull | Test::HdrSaturation => {
            "In the screen's own menu, choose its HDR mode with the least processing (often Standard or True Black), then look again."
        }
    }
}

/// Why a test has no control on this screen.
fn no_control(test: Test) -> &'static str {
    match test {
        Test::WhiteSaturation => "This screen doesn't let the PC set its contrast.",
        Test::Sharpness => "This screen doesn't let the PC set its sharpness.",
        _ => "Only the screen itself changes this: this test is a check.",
    }
}

/// A control's name.
pub fn control_name(control: Control) -> &'static str {
    match control {
        Control::Brightness => "Brightness",
        Control::Panel => "Brightness (Windows)",
        Control::Contrast => "Contrast",
        Control::Sharpness => "Sharpness",
        Control::Black => "Black level",
        Control::Gamma => "Gamma",
        Control::Warmth => "Warmth",
        Control::HdrBlack => "Darkest black",
        Control::HdrPeak => "Peak brightness",
        Control::HdrFull => "Full-screen brightness",
        Control::HdrSaturation => "Colour saturation",
    }
}

/// `control`'s value `v` with its unit, in the UI's language.
pub fn value_text(control: Control, v: f64) -> String {
    let n = shown(control, v);
    match calibration::unit(control) {
        Unit::None => n,
        Unit::Nits => trf("{} nits", &[&n]),
        Unit::Percent => trf("{} %", &[&n]),
    }
}

/// "Brightness 50 → 62" (the arrow follows the reading direction).
pub fn change_text(control: Control, start: &Values, now: &Values) -> String {
    let (before, after) = (
        value_text(control, start.get(control)),
        value_text(control, now.get(control)),
    );
    if before == after {
        trf("{}: {}, as it was", &[&tr(control_name(control)), &before])
    } else {
        trf(
            "{}: {} → {}",
            &[&tr(control_name(control)), &before, &after],
        )
    }
}

/// What a read-back found, said plainly, and whether it took.
fn proof_text(proof: &Proof, checked: Checked) -> (String, bool) {
    let took = checked == Checked::Took;
    let text = match (proof, checked) {
        (Proof::Level(c), Checked::Took) => {
            trf("{}: the screen reports the new value.", &[&tr(control_name(*c))])
        }
        (Proof::Level(c), Checked::Reports(v)) => trf(
            "{}: the screen reports {}; it may not take changes from the PC.",
            &[&tr(control_name(*c)), &v],
        ),
        (Proof::Level(c), _) => trf("{}: the screen didn't answer.", &[&tr(control_name(*c))]),
        (Proof::Curve, Checked::Took) => tr("Colour curve: the graphics card has it.").to_owned(),
        (Proof::Curve, Checked::Silent) => {
            tr("Colour curve: the graphics driver didn't say which curve it has.").to_owned()
        }
        (Proof::Curve, _) => tr(
            "Colour curve: the graphics card has another one; an app or the driver's own settings may have put it back.",
        )
        .to_owned(),
        (Proof::Profile(name), Checked::Took) => trf("Windows uses the profile {}.", &[name]),
        (Proof::Profile(name), _) => trf("Windows doesn't use the profile {} yet.", &[name]),
    };
    (text, took)
}

/// That the screen, or for its curve the graphics card, said no to
/// `control`'s value.
pub fn refused_text(control: Control) -> String {
    match control {
        Control::Black | Control::Gamma | Control::Warmth => {
            tr("Colour curve: the graphics card didn't take it.").to_owned()
        }
        _ => trf(
            "{}: the screen didn't answer.",
            &[&tr(control_name(control))],
        ),
    }
}

/// `control`'s line under its test: what it changed, or that it couldn't.
fn line_text(open: &Open, control: Control) -> String {
    // The curve's three are refused as one.
    let what = match control {
        Control::Black | Control::Warmth => Control::Gamma,
        other => other,
    };
    if device::refused(&open.screen).contains(&what) {
        return refused_text(control);
    }
    change_text(control, &open.start, &open.now.get())
}

/// The screen took a value again, or said no to one: the lines say so.
pub fn refused() {
    let Some(open) = open_now() else {
        return;
    };
    for (test, line) in open.tests.iter().zip(open.lines.borrow().iter()) {
        if let (Some(c), Some(line)) = (control(*test, &open.screen.can), line) {
            let _ = line.set_text(&line_text(&open, c));
        }
    }
}

/// The screen's scale: its pixels to a DIP.
fn scale_of(screen: &Screen) -> f32 {
    use windows::Win32::Graphics::Gdi::HMONITOR;
    if device::with_fake(|_| ()).is_some() {
        return 1.0;
    }
    super::bar::monitor_scale(HMONITOR(screen.hmonitor as *mut _)).max(1.0)
}

/// Where the card goes on `screen` (desktop pixels), where the pattern
/// goes beside it (the screen's pixels), and the examples' size (DIP).
fn place(screen: &Screen, scale: f32, rtl: bool) -> (RECT, Area, (f32, f32)) {
    let [left, top, right, bottom] = screen.rect;
    let (w, h) = ((right - left).max(1), (bottom - top).max(1));
    let (w_dip, h_dip) = (w as f32 / scale, h as f32 / scale);
    let card_w = (w_dip * CARD_SHARE)
        .clamp(CARD_LEAST, CARD_MOST)
        .min(w_dip - 2.0 * MARGIN);
    let card_h = (h_dip - 2.0 * MARGIN).min(CARD_TALLEST);
    let (cw, ch, m) = (
        (card_w * scale).round() as i32,
        (card_h * scale).round() as i32,
        (MARGIN * scale).round() as i32,
    );
    let x = if rtl { left + m } else { right - m - cw };
    let y = top + (h - ch) / 2;
    let card = RECT {
        left: x,
        top: y,
        right: x + cw,
        bottom: y + ch,
    };
    let rest = (w - cw - 2 * m).max(1) as u32;
    let area = if rtl {
        ((cw + 2 * m) as u32, 0, rest, h as u32)
    } else {
        (0, 0, rest, h as u32)
    };
    // Two examples side by side across the card, at most 16:9 tall, shorter
    // on a short screen.
    let across = (card_w - 2.0 * space::CARD_PADDING - EXAMPLE_GAP) / 2.0;
    let tall = (across * 9.0 / 16.0).min(((card_h - 520.0) / 1.5).clamp(80.0, 150.0));
    (card, area, (across.floor(), tall.floor()))
}

/// Opens the wizard of `kind` on `screen`, which the page calls `name`; one
/// already open closes first.
pub fn open(screen: Screen, name: String, kind: Kind) -> Result<()> {
    close();
    let Some(ui) = Ui::current() else {
        return Ok(());
    };
    let rtl = crate::i18n::is_arabic();
    let scale = scale_of(&screen);
    let (card, area, example) = place(&screen, scale, rtl);
    let tests = calibration::tests(kind, &screen.can);
    device::begin(&screen);
    let start = device::values(&screen);
    let outcome = crate::screen_results::load().remove(&screen.id);
    let hdr = screen.can.hdr;
    let pattern = if hdr {
        None
    } else {
        Some(PatternWindow::new(screen.rect)?)
    };
    let window = Window::island(&ui, card, Theme::Dark, scale)?;
    window.set_title(tr(match kind {
        Kind::Quick => "Quick check",
        Kind::Full => "Full calibration",
    }))?;
    if let (Some(p), Some(hwnd)) = (&pattern, window.hwnd()) {
        p.own(hwnd);
    }
    let open = Rc::new(Open {
        screen,
        name,
        kind,
        tests,
        start,
        now: Cell::new(start),
        step: Cell::new(0),
        helping: RefCell::default(),
        before: Cell::new(false),
        kept: RefCell::default(),
        was_kept: Cell::new(false),
        outcome,
        proved: RefCell::default(),
        pattern,
        hdr: RefCell::default(),
        saturated: Cell::new(start.hdr_saturation),
        window: window.clone(),
        view: RefCell::default(),
        area,
        example,
        lines: RefCell::default(),
    });
    let weak = Rc::downgrade(&open);
    let build: vanta_ui::view::Build = Rc::new(move |b| match weak.upgrade() {
        Some(open) => build(b, &open),
        None => Ok(()),
    });
    let view = View::new(
        &ui,
        &window,
        Theme::Dark,
        super::direction(),
        super::menu::words(),
        build,
    )?;
    view.on_input(|_, event| {
        if let Event::Key(_, chord) = event {
            if chord.mods == Mods::NONE && chord.key == Key::ESCAPE {
                later(close);
            }
        }
        Ok(())
    });
    *open.view.borrow_mut() = Some(view);
    OPEN.with(|o| *o.borrow_mut() = Some(Rc::clone(&open)));
    show_pattern(&open);
    window.show(true);
    window.take_foreground();
    if hdr {
        // The HDR picture's window shows from its own thread: the card
        // goes back above it once it has.
        for ms in [300, 1000] {
            let _ = ui.after(Duration::from_millis(ms), raise);
        }
    }
    Ok(())
}

/// The card above the HDR picture again.
fn raise() {
    if let Some(open) = open_now() {
        open.window.show(true);
    }
}

/// `f` once the input being handled is done.
fn later(f: fn()) {
    if let Some(poster) = Ui::current().and_then(|ui| ui.poster().ok()) {
        poster.post(f);
    }
}

/// What the screen shows for the step now: its test's pattern, the
/// gradients on the summary.
fn show_pattern(open: &Open) {
    let test = open.test().unwrap_or(Test::Banding);
    let now = open.now.get();
    if open.screen.can.hdr {
        if device::with_fake(|_| ()).is_some() {
            return;
        }
        let shown = if open.before.get() { open.start } else { now };
        let picture = hdr_picture(test, &now, shown.hdr_saturation / open.saturated.get());
        let mut slot = open.hdr.borrow_mut();
        match slot.as_ref() {
            Some(w) => {
                if let Ok(mut p) = w.picture.lock() {
                    *p = picture;
                }
            }
            None => *slot = Some(crate::hdr_cal::open(open.screen.rect, picture)),
        }
        return;
    }
    if let Some(p) = &open.pattern {
        let [l, t, r, b] = open.screen.rect;
        let (w, h) = ((r - l).max(1) as u32, (b - t).max(1) as u32);
        p.show(patterns::pattern(test, w, h, open.area));
    }
}

/// The HDR picture of `test` at `now`'s values, its colours at `saturation`,
/// which the summary shows too.
fn hdr_picture(test: Test, now: &Values, saturation: f32) -> crate::hdr_cal::Picture {
    use crate::hdr_cal::Picture;
    match test {
        Test::HdrBlack => Picture {
            mode: 0,
            nits: now.hdr_black,
            saturation: 1.0,
        },
        Test::HdrPeak => Picture {
            mode: 1,
            nits: now.hdr_peak,
            saturation: 1.0,
        },
        Test::HdrFull => Picture {
            mode: 2,
            nits: now.hdr_full,
            saturation: 1.0,
        },
        _ => Picture {
            mode: 3,
            nits: 0.0,
            saturation,
        },
    }
}

/// Closes the wizard. Not kept, everything goes back as it was; kept, the
/// result stays (After, if Before was showing).
pub fn close() {
    if let Some(open) = OPEN.with(|o| o.borrow_mut().take()) {
        shut(&open, &open.screen);
    }
}

/// The screens may be others. The wizard's window, its pattern and the calls
/// that reach the screen are for the screen as it was: once it is somewhere
/// else, in HDR or out of it, the wizard closes and everything goes back as
/// it was.
pub fn follow() {
    let Some(open) = open_now() else {
        return;
    };
    let was = &open.screen;
    let now = device::now(was);
    let same = |s: &Screen| {
        s.device == was.device
            && s.hmonitor == was.hmonitor
            && s.rect == was.rect
            && s.can.hdr == was.can.hdr
    };
    if now.as_ref().is_some_and(same) {
        return;
    }
    OPEN.with(|o| o.borrow_mut().take());
    match now {
        // What it kept is of HDR or not as it began.
        Some(now) => shut(
            &open,
            &Screen {
                can: was.can,
                ..now
            },
        ),
        // Gone: nothing reaches it. What was kept stays, for the page to undo.
        None => finish(&open),
    }
}

/// Closes `open`, whose screen is reached as `screen` now.
fn shut(open: &Open, screen: &Screen) {
    let now = open.now.get();
    let kept = matches!(*open.kept.borrow(), Some(Ok(_)));
    if !kept {
        if open.was_kept.get() {
            device::go_back(screen, &now, &open.start, open.outcome.clone());
        } else {
            device::put_all(screen, &now, &open.start);
        }
    } else if open.before.get() {
        device::put_all(screen, &open.start, &now);
    }
    finish(open);
}

/// Undoes the calibration and closes.
fn undo() {
    let Some(open) = OPEN.with(|o| o.borrow_mut().take()) else {
        return;
    };
    let now = if open.before.get() {
        open.start
    } else {
        open.now.get()
    };
    device::go_back(&open.screen, &now, &open.start, open.outcome.clone());
    finish(&open);
}

fn finish(open: &Open) {
    open.hdr.borrow_mut().take();
    open.view.borrow_mut().take();
    open.window.close();
    if let Some(p) = &open.pattern {
        p.hide();
    }
    let hook = ON_CLOSED.with(|c| c.borrow().clone());
    if let Some(f) = hook {
        f();
    }
}

/// Builds the card again with the state as it is.
fn rebuild() {
    let Some(open) = open_now() else {
        return;
    };
    let view = open.view.borrow().clone();
    if let Some(view) = view {
        if let Err(e) = view.restyle(Theme::Dark, super::direction(), super::menu::words()) {
            crate::log::error("calibrate", &e);
        }
    }
}

/// Keeps the result and reads back what the screen took, on a thread.
fn keep_and_prove(open: &Rc<Open>) {
    let now = open.now.get();
    let kept = device::keep(&open.screen, &open.start, &now, open.outcome.as_ref());
    if kept.is_ok() {
        open.was_kept.set(true);
        open.saturated.set(now.hdr_saturation);
    }
    let profile = kept.clone().unwrap_or_default();
    *open.kept.borrow_mut() = Some(kept);
    *open.proved.borrow_mut() = None;
    open.before.set(false);
    let Some(poster) = Ui::current().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    let (screen, controls) = (open.screen.clone(), open.controls());
    let started = std::thread::Builder::new()
        .name("calibration-proof".into())
        .spawn(move || {
            // The worker puts DDC/CI levels on a moment after the slider.
            std::thread::sleep(Duration::from_millis(400));
            let proved = device::prove(&screen, &now, &controls, &profile);
            poster.post(move || {
                if let Some(open) = open_now() {
                    *open.proved.borrow_mut() = Some(proved);
                    rebuild();
                }
            });
        });
    if let Err(e) = started {
        crate::log::error("calibrate", &e);
    }
}

fn build(b: &mut Builder, open: &Rc<Open>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let card = Card::new(&cx, b.tree(), space::SCALE[4])?;
    let page = b.page();
    let node = card.node();
    let props = b.tree().props(node);
    b.tree().set_props(
        node,
        Props {
            align: Some((Align::Stretch, Align::Stretch)),
            flex: 1.0,
            ..props
        },
    );
    b.tree().append(page, node);
    let content = card.content();
    b.still(card);

    // The head: what this is, on which screen, and Close.
    let head = b.tree().add(
        LayoutKind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(content, head);
    let names = b.tree().add(
        LayoutKind::Stack(Stack::column().gap(space::SCALE[0])),
        Props::flex(1.0),
    );
    b.tree().append(head, names);
    let title = Label::new(
        &cx,
        b.tree(),
        tr(match open.kind {
            Kind::Quick => "Quick check",
            Kind::Full => "Full calibration",
        }),
        Style::TITLE,
        TEXT_PRIMARY,
    )
    .heading();
    b.tree().append(names, title.node());
    b.still(title);
    let which = Label::new(
        &cx,
        b.tree(),
        open.name.clone(),
        Style::CAPTION,
        TEXT_SECONDARY,
    );
    b.tree().append(names, which.node());
    b.still(which);
    let shut = IconButton::new(&cx, b.tree(), Icon::X, tr("Close"), Variant::Ghost)?;
    shut.on_invoke(|| later(close));
    b.tree().append(head, shut.node());
    b.live(shut);

    // The stepper and its steps.
    let mut steps: Vec<&str> = open.tests.iter().map(|t| tr(test_name(*t))).collect();
    steps.push(tr("Result"));
    let wizard = Wizard::new(
        &cx,
        b.tree(),
        &WizardWords {
            name: tr("Calibration steps"),
            steps: &steps,
            back: tr("Back"),
            next: tr("It looks right"),
            finish: tr("Done"),
        },
        open.step.get(),
    )?;
    let wnode = wizard.node();
    let props = b.tree().props(wnode);
    b.tree().set_props(
        wnode,
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    b.tree().append(content, wnode);
    let mut lines = Vec::new();
    for (i, test) in open.tests.iter().enumerate() {
        lines.push(test_step(b, open, &wizard, i, *test)?);
    }
    *open.lines.borrow_mut() = lines;
    summary(b, open, &wizard)?;
    let weak = Rc::downgrade(open);
    wizard.on_step(move |i| {
        let Some(open) = weak.upgrade() else {
            return;
        };
        open.step.set(i);
        if i == open.last() {
            keep_and_prove(&open);
            later(rebuild);
        } else if open.kept.borrow().is_some() {
            // Back from the summary: kept again when it comes back.
            if open.before.replace(false) {
                device::put_all(&open.screen, &open.start, &open.now.get());
            }
            *open.kept.borrow_mut() = None;
        }
        show_pattern(&open);
    });
    wizard.on_finish(|| later(close));
    b.live(wizard);
    Ok(())
}

/// Step `i`, the test `test`: what to look for, the examples, its control
/// and what it changed, and "Still not right". Returns its "what changed"
/// line.
fn test_step(
    b: &mut Builder,
    open: &Rc<Open>,
    wizard: &Wizard,
    i: usize,
    test: Test,
) -> Result<Option<Value>> {
    let cx = Rc::clone(b.cx());
    let step = wizard.content(i);
    let set = |b: &mut Builder, node: NodeId| {
        let props = b.tree().props(node);
        b.tree().set_props(
            node,
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..props
            },
        );
        b.tree().append(step, node);
    };
    let what = Label::new(&cx, b.tree(), tr(sentence(test)), Style::BODY, TEXT_PRIMARY);
    set(b, what.node());
    b.still(what);

    // Right and wrong, side by side.
    let pair = b.tree().add(
        LayoutKind::Stack(Stack::row().gap(EXAMPLE_GAP).align(Align::Start)),
        Props::default(),
    );
    set(b, pair);
    let (w, h) = open.example;
    let scale = open.window.scale();
    let (pw, ph) = ((w * scale).round() as u32, (h * scale).round() as u32);
    let (right, wrong) = patterns::examples(test, pw.max(2), ph.max(2));
    for (canvas, words, tone) in [
        (right, "Looks right", Tone::Ok),
        (wrong, "Looks wrong", Tone::Danger),
    ] {
        let column = b.tree().add(
            LayoutKind::Stack(Stack::column().gap(space::SCALE[2]).align(Align::Start)),
            Props::default(),
        );
        b.tree().append(pair, column);
        let picture = Picture::sized(&cx, b.tree(), w, h);
        picture.set_pixels(Some(Rc::new(Pixels {
            width: canvas.width,
            height: canvas.height,
            bgra: canvas.bgra,
        })))?;
        b.tree().append(column, picture.node());
        b.still(picture);
        let badge = Badge::new(&cx, b.tree(), tr(words), tone)?;
        b.tree().append(column, badge.node());
        b.still(badge);
    }

    // Its control, or why there is none.
    let line = match control(test, &open.screen.can) {
        Some(c) => {
            let (min, max, step_by) = range(c, &open.screen.can);
            let now = open.now.get();
            let slider = Slider::new(
                &cx,
                b.tree(),
                tr(control_name(c)),
                Range {
                    min,
                    max,
                    value: now.get(c).clamp(min, max),
                    step: step_by,
                },
            )?
            .format(move |v| value_text(c, v));
            let line =
                Value::new(&cx, b.tree(), line_text(open, c), Style::BODY, TEXT_PRIMARY).status();
            set(b, line.node());
            set(b, slider.node());
            let weak = Rc::downgrade(open);
            let shown_line = line.clone();
            slider.on_change(move |v| {
                let Some(open) = weak.upgrade() else {
                    return;
                };
                let mut now = open.now.get();
                now.set(c, v);
                open.now.set(now);
                device::put(&open.screen, c, &now);
                if open.screen.can.hdr {
                    show_pattern(&open);
                }
                let _ = shown_line.set_text(&line_text(&open, c));
            });
            b.live(slider);
            b.still(line.clone());
            Some(line)
        }
        None => {
            let banner = Banner::new(&cx, b.tree(), Tone::Info, tr(no_control(test)), None)?;
            set(b, banner.node());
            b.still(banner);
            None
        }
    };

    // "Still not right": what the screen's own menu changes.
    if open.helping.borrow().contains(&i) || control(test, &open.screen.can).is_none() {
        let help = Label::new(
            &cx,
            b.tree(),
            tr(screen_menu(test)),
            Style::BODY,
            TEXT_SECONDARY,
        );
        set(b, help.node());
        b.still(help);
    } else {
        let still = Button::new(&cx, b.tree(), tr("Still not right"), Variant::Secondary)?;
        let weak = Rc::downgrade(open);
        still.on_invoke(move || {
            if let Some(open) = weak.upgrade() {
                open.helping.borrow_mut().insert(i);
                later(rebuild);
            }
        });
        let props = b.tree().props(still.node());
        b.tree().set_props(
            still.node(),
            Props {
                align: Some((Align::Start, Align::Start)),
                ..props
            },
        );
        b.tree().append(step, still.node());
        b.live(still);
    }
    Ok(line)
}

/// The last step: what changed, Before and After, the profile kept, what
/// the screen reports, and Undo.
fn summary(b: &mut Builder, open: &Rc<Open>, wizard: &Wizard) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let step = wizard.content(open.last());
    let add = |b: &mut Builder, node: NodeId| {
        let props = b.tree().props(node);
        b.tree().set_props(
            node,
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..props
            },
        );
        b.tree().append(step, node);
    };
    let now = open.now.get();
    let changed = changes(&open.start, &now, &open.controls());
    let head = Label::new(
        &cx,
        b.tree(),
        tr("What changed"),
        Style::BODY_STRONG,
        TEXT_PRIMARY,
    );
    add(b, head.node());
    b.still(head);
    if changed.is_empty() {
        let none = Label::new(
            &cx,
            b.tree(),
            tr("Nothing: the screen already looked right."),
            Style::BODY,
            TEXT_SECONDARY,
        );
        add(b, none.node());
        b.still(none);
    }
    let list = b.tree().add(
        LayoutKind::Stack(Stack::column().gap(space::SCALE[2])),
        Props::default(),
    );
    if !changed.is_empty() {
        add(b, list);
    }
    for c in &changed {
        let line = Label::new(
            &cx,
            b.tree(),
            change_text(c.control, &open.start, &now),
            Style::BODY,
            TEXT_SECONDARY,
        );
        b.tree().append(list, line.node());
        b.still(line);
    }
    if !changed.is_empty() {
        let compare = Segmented::new(
            &cx,
            b.tree(),
            tr("Compare"),
            &[tr("Before"), tr("After")],
            usize::from(!open.before.get()),
        )?;
        let weak = Rc::downgrade(open);
        compare.on_change(move |i| {
            let Some(open) = weak.upgrade() else {
                return;
            };
            let before = i == 0;
            if open.before.replace(before) == before {
                return;
            }
            let now = open.now.get();
            if before {
                device::put_all(&open.screen, &now, &open.start);
            } else {
                device::put_all(&open.screen, &open.start, &now);
            }
            if open.screen.can.hdr {
                show_pattern(&open);
            }
        });
        let props = b.tree().props(compare.node());
        b.tree().set_props(
            compare.node(),
            Props {
                align: Some((Align::Start, Align::Start)),
                ..props
            },
        );
        b.tree().append(step, compare.node());
        b.live(compare);
    }

    // The profile kept.
    let kept = open.kept.borrow().clone();
    match kept {
        Some(Ok(name)) if !name.is_empty() => {
            let line = Label::new(
                &cx,
                b.tree(),
                trf("Kept as the colour profile {}.", &[&name]),
                Style::BODY,
                TEXT_PRIMARY,
            );
            add(b, line.node());
            b.still(line);
        }
        // The curve is no matter of HDR's.
        Some(Ok(_)) if !open.screen.can.hdr => {
            let line = Label::new(
                &cx,
                b.tree(),
                tr("No colour profile needed: the colour curve is as Windows had it."),
                Style::BODY,
                TEXT_PRIMARY,
            );
            add(b, line.node());
            b.still(line);
        }
        Some(Err(e)) => {
            let banner = Banner::new(
                &cx,
                b.tree(),
                Tone::Danger,
                &trf("It couldn't be kept: {}", &[&tr(&e)]),
                None,
            )?;
            add(b, banner.node());
            b.still(banner);
        }
        Some(Ok(_)) | None => {}
    }

    // What the screen and Windows report.
    let proved = open.proved.borrow().clone();
    match proved {
        None if open.kept.borrow().is_some() => {
            let reading = Label::new(
                &cx,
                b.tree(),
                tr("Checking that the screen took it…"),
                Style::BODY,
                TEXT_SECONDARY,
            );
            add(b, reading.node());
            b.still(reading);
        }
        None => {}
        Some(proved) => {
            let list = b.tree().add(
                LayoutKind::Stack(Stack::column().gap(space::SCALE[2])),
                Props::default(),
            );
            add(b, list);
            for (proof, checked) in &proved {
                let (text, took) = proof_text(proof, *checked);
                let row = b.tree().add(
                    LayoutKind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Start)),
                    Props::default(),
                );
                b.tree().append(list, row);
                let badge = Badge::new(
                    &cx,
                    b.tree(),
                    tr(if took { "Confirmed" } else { "Not confirmed" }),
                    if took { Tone::Ok } else { Tone::Warn },
                )?;
                b.tree().append(row, badge.node());
                b.still(badge);
                let words = Label::new(&cx, b.tree(), text, Style::BODY, TEXT_SECONDARY);
                let node = words.node();
                let props = b.tree().props(node);
                b.tree().set_props(node, Props { flex: 1.0, ..props });
                b.tree().append(row, node);
                b.still(words);
            }
        }
    }

    let back = Button::new(&cx, b.tree(), tr("Undo"), Variant::Secondary)?.icon(Icon::RotateCcw);
    back.on_invoke(|| later(undo));
    let props = b.tree().props(back.node());
    b.tree().set_props(
        back.node(),
        Props {
            align: Some((Align::Start, Align::Start)),
            ..props
        },
    );
    b.tree().append(step, back.node());
    b.live(back);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibration::Can;

    #[test]
    fn the_card_is_at_the_end_side_and_the_pattern_beside_it() {
        let screen = device::fake_screen(0, "Left", [0, 0, 1920, 1080], Can::default());
        let (card, area, example) = place(&screen, 1.0, false);
        // 40 % of 1920 is 768: at most 680 wide, 24 in from the right,
        // at most 760 tall, in the middle.
        assert_eq!((card.left, card.right), (1920 - 24 - 680, 1920 - 24));
        assert_eq!((card.top, card.bottom), (160, 1080 - 160));
        assert_eq!(area, (0, 0, 1920 - 680 - 48, 1080));
        assert!(example.0 > example.1 && example.1 >= 80.0);
        // Arabic: the card on the left, the pattern on the right.
        let (card, area, _) = place(&screen, 1.5, true);
        assert_eq!(card.left, 36);
        assert_eq!(area.0, (card.right - card.left) as u32 + 72);
    }

    #[test]
    fn what_changed_reads_as_before_and_after() {
        crate::i18n::set_language("en");
        let can = Can {
            brightness: Some((0, 50, 100)),
            ..Can::default()
        };
        let start = Values::of(&can, Default::default());
        let mut now = start;
        now.set(Control::Brightness, 62.0);
        assert_eq!(
            change_text(Control::Brightness, &start, &now),
            "Brightness: 50 → 62"
        );
        assert_eq!(
            change_text(Control::Gamma, &start, &now),
            "Gamma: 1.00, as it was"
        );
        assert_eq!(value_text(Control::HdrPeak, 600.0), "600 nits");
    }
}
