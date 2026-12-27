//! VANTA's toasts outside its settings window (`02` §9): the alerts' and
//! their test's, at the foot of the main screen's work area, at its end.
//!
//! As the tray menu's (`menu.rs`), the toaster is in a hidden window of
//! its own: the window is made for the first toast, on the main screen
//! (the screen Windows shows its own notifications on), and goes with the
//! last one, so nothing is kept while no toast shows. The toasts are
//! `vanta-ui`'s: 360 DIP, Frosted, an icon, a title and one line; a
//! critical one has a `danger` bar and stays until it is dismissed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use vanta_ui::icon::Icon;
use vanta_ui::ui::Ui;
use vanta_ui::view::{Build, View};
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::{Message, Toaster};
use vanta_ui::window::{Window, WindowOptions};
use windows::core::{Error, Result};
use windows::Win32::Foundation::E_FAIL;

use crate::i18n::tr;
use crate::lock_ext::LockSafe;

struct Host {
    ui: Weak<Ui>,
    window: Window,
    _view: View,
    toaster: Toaster,
}

/// What a toast's buttons do: told which, by its place.
type Act = Box<dyn FnOnce(usize)>;

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    /// Each showing toast's, by its id.
    static ACTS: RefCell<HashMap<u64, Act>> = RefCell::default();
}

/// Shows `message` with `ui`; its button does `act`, once the press is
/// handled. Its id.
pub fn show_with(ui: &Rc<Ui>, message: Message, act: impl FnOnce() + 'static) -> Result<u64> {
    show_choices(ui, message, |_| act())
}

/// Shows `message` with `ui`, whose buttons are more than one: `act` is
/// told the place of the one pressed.
pub fn show_choices(
    ui: &Rc<Ui>,
    message: Message,
    act: impl FnOnce(usize) + 'static,
) -> Result<u64> {
    let id = show(ui, message)?;
    ACTS.with(|a| a.borrow_mut().insert(id, Box::new(act)));
    Ok(id)
}

/// What was said on other threads, not shown yet: a title and its line.
static SAID: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Wakes the app's thread for it ([`follow`]).
static WAKE: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);

/// Says, from any thread, that something did not work.
pub fn say(title: &str, line: &str) {
    SAID.lock_safe().push((title.to_owned(), line.to_owned()));
    if let Some(wake) = WAKE.lock_safe().as_ref() {
        wake();
    }
}

/// It is said once in so long that a change could not be saved: a slider
/// on its way is many changes.
const AGAIN: Duration = Duration::from_secs(10);

/// Logs and says that a change of the settings, in `what`, could not be
/// written: the control shows it, and it is gone when VANTA is started
/// again.
pub fn unsaved(what: &str, e: &dyn std::fmt::Display) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    crate::log::error(what, e);
    let mut last = LAST.lock_safe();
    if last.is_none_or(|at| at.elapsed() > AGAIN) {
        *last = Some(Instant::now());
        say(tr("Not saved"), tr("The settings can't be written now."));
    }
}

/// `wake` is called on [`say`]'s thread when there is something to show.
pub fn follow(wake: impl Fn() + Send + 'static) {
    *WAKE.lock_safe() = Some(Box::new(wake));
}

/// What was said, on the app's thread: shown with `ui` (made only then).
/// True when a toast showed.
pub fn arrived(ui: &dyn Fn() -> Result<Rc<Ui>>) -> Result<bool> {
    let said = std::mem::take(&mut *SAID.lock_safe());
    for (title, line) in &said {
        let message = Message::new(Icon::TriangleExclamationPoint, title, line).tone(Tone::Warn);
        // One that cannot show takes none of the others with it.
        if let Err(e) = ui().and_then(|ui| show(&ui, message)) {
            crate::log::error("toasts", &e);
        }
    }
    Ok(!said.is_empty())
}

/// The button `k` of toast `id` was pressed.
fn acted(id: u64, k: usize) {
    let act = ACTS.with(|a| a.borrow_mut().remove(&id));
    let ui = HOST.with(|h| h.borrow().as_ref().and_then(|h| h.ui.upgrade()));
    if let (Some(act), Some(ui)) = (act, ui) {
        if let Err(e) = ui.after(Duration::ZERO, move || act(k)) {
            crate::log::error("toasts", &e);
        }
    }
}

/// Shows `message` with `ui`: its id.
pub fn show(ui: &Rc<Ui>, message: Message) -> Result<u64> {
    let toaster = match toaster() {
        Some(t) => t,
        None => {
            let host = make(ui)?;
            let t = host.toaster.clone();
            HOST.with(|h| *h.borrow_mut() = Some(host));
            t.leave_out_of_captures(super::capture_host::captures());
            t
        }
    };
    Ok(toaster.push(message))
}

/// The toaster, while a toast shows (tests).
pub fn toaster() -> Option<Toaster> {
    HOST.with(|h| h.borrow().as_ref().map(|h| h.toaster.clone()))
}

/// The window that owns the toasts' own window, while there is one
/// (tests).
pub fn host_window() -> Option<Window> {
    HOST.with(|h| h.borrow().as_ref().map(|h| h.window.clone()))
}

/// VANTA records now, or no more: its toasts are no part of a video.
pub fn leave_out_of_captures(on: bool) {
    if let Some(t) = toaster() {
        t.leave_out_of_captures(on);
    }
}

/// Whether a toast shows: the app keeps its UI while one does.
pub fn showing() -> bool {
    toaster().is_some_and(|t| !t.showing().is_empty())
}

/// Takes every toast away at once (the panic key, the UI let go).
pub fn let_go() {
    let host = HOST.with(|h| h.borrow_mut().take());
    if let Some(host) = host {
        host.window.close();
    }
    // Those of the toasts that went without a press.
    drop(ACTS.with(|a| std::mem::take(&mut *a.borrow_mut())));
}

fn make(ui: &Rc<Ui>) -> Result<Host> {
    let theme = super::appearance::theme();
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
    // On the main screen, whose corner `(0, 0)` is.
    window.move_to(0, 0);
    let slot: Rc<RefCell<Option<Toaster>>> = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            let layer = b.layer().clone();
            let cx = Rc::clone(b.cx());
            let toaster = Toaster::new(&cx, &layer, b.tree())?;
            toaster.on_choice(acted);
            toaster.on_dismiss(|_| gone_later());
            b.floating(toaster.clone());
            *slot.borrow_mut() = Some(toaster);
            Ok(())
        })
    };
    let view = View::new(
        ui,
        &window,
        theme,
        super::direction(),
        super::menu::words(),
        build,
    )?;
    let toaster = slot
        .borrow_mut()
        .take()
        .ok_or_else(|| Error::new(E_FAIL, "the toasts' window has no toaster"))?;
    toaster.take_window(&window);
    Ok(Host {
        ui: Rc::downgrade(ui),
        window,
        _view: view,
        toaster,
    })
}

/// The words of `message` an alert's one line would cut, in the app's
/// language: its title or its line (tests).
#[cfg(test)]
pub fn cut(message: &Message) -> Option<String> {
    use vanta_ui::text::{Para, Style, Text};
    use vanta_ui::tokens::{icon::BOX, space, widget};
    // Beside the icon, and the room a button would be apart by.
    let beside = if message.picture.is_some() {
        widget::TOAST_PICTURE.0
    } else {
        BOX
    };
    let mut room = widget::TOAST - 2.0 * widget::TOAST_PAD - beside - 2.0 * space::SCALE[3];
    if let (Some(label), 0) = (&message.action, message.others.len()) {
        let text = Text::new().unwrap();
        let para = Para::new(super::direction()).single_line();
        let w = text.measure(label, Style::BODY, para, f32::INFINITY);
        room -= w.unwrap().w + 2.0 * space::SCALE[3];
    }
    let text = Text::new().unwrap();
    let para = Para::new(super::direction()).single_line();
    [
        (&message.title, Style::BODY_STRONG),
        (&message.line, Style::BODY),
    ]
    .into_iter()
    .find_map(|(words, style)| {
        let w = text.measure(words, style, para, f32::INFINITY).unwrap().w;
        (w > room).then(|| format!("{words}: {w} in {room}"))
    })
}

/// A toast went: once it is gone and none shows, the window goes too, and
/// the app may let its UI go.
fn gone_later() {
    let ui = HOST.with(|h| h.borrow().as_ref().and_then(|h| h.ui.upgrade()));
    let Some(ui) = ui else {
        return;
    };
    let _ = ui.after(Duration::ZERO, || {
        if showing() {
            return;
        }
        let_go();
        if let Some(app) = super::App::running() {
            app.toasts_gone();
        }
    });
}
