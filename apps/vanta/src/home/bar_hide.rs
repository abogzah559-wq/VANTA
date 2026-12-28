//! Hiding the bar (`04` S1.8): never (Windows 11's default: the bar keeps
//! its strip of the screen), always (Windows' "Automatically hide the
//! taskbar": it keeps no strip, slides off its edge and comes back when the
//! pointer touches the edge), or smart (Muelle's intelligent hiding: as
//! always, but only while the window in front reaches under the bar).
//!
//! As Muelle's dock (`apps/dock/src/app/visibility.rs`, MIT): what the bar
//! shows slides off with its fast spring (ω 36); then only [`REVEAL`]
//! pixels of its window are left, along the edge, where the pointer brings
//! it back at once. The window itself stays on its screen: past the edge it
//! would lie over the screen beside it, and take that one's clicks. It hides [`DELAY`] after the pointer leaves it,
//! and not while the pointer is over it, an app's windows or menu shows, or
//! a panel it opened (Start, Search, Quick Settings) is open. An app asking
//! for attention brings it out until none does.
//!
//! Smart hiding follows the window in front without polling: Windows says
//! when another comes to the front, when one moves (the one in front only,
//! taken every [`SETTLE`] at most) and when a move or resize ends. A window
//! of an app the bar shows covers it when its frame (as the window manager
//! draws it, without the invisible resize borders) reaches into the bar's
//! resting place, minimised windows never; the desktop in front shows it;
//! anything else (Search, a flyout) keeps it as it was, as Muelle's does.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_core::bar_look::Hide;
use vanta_shell::tracker;
use vanta_ui::motion::Spring;
use vanta_ui::ui::Ui;
use vanta_ui::window::{WeakWindow, Window};
use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, IsIconic, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MOVESIZEEND, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};
use windows::UI::Composition::CompositionPropertySet;
use windows_numerics::Matrix4x4;

/// Muelle's fast spring for the bar sliding off and back: ω 36, critically
/// damped.
pub const SPRING: Spring = Spring {
    damping: 1.0,
    period: std::f32::consts::TAU / 36.0,
};
/// The pixels of a hidden bar left along the screen's edge.
pub const REVEAL: i32 = 2;
/// From the pointer leaving the bar to its hiding.
pub const DELAY: Duration = Duration::from_millis(300);
/// The moves of the window in front are taken this often at most.
pub const SETTLE: Duration = Duration::from_millis(40);

/// One screen's bar hiding as the look says (see the module). Cloning
/// gives another handle to the same.
#[derive(Clone)]
pub struct Hider(Rc<Inner>);

struct Inner {
    ui: Weak<Ui>,
    window: WeakWindow,
    mode: Hide,
    top: bool,
    /// The window's place at rest, physical pixels.
    rest: RECT,
    /// `y`: how far what the bar shows has slid, DIPs.
    props: CompositionPropertySet,
    hidden: Cell<bool>,
    /// The pointer is over the bar.
    over: Cell<bool>,
    /// Smart: a window in front reaches under the bar.
    covered: Cell<bool>,
    /// An app asks for attention: out until none does.
    asking: Cell<bool>,
    /// The hide waiting, by number: a later one stands for it.
    waiting: Cell<u64>,
    /// Something of the bar's is open (an app's windows, its menu, a
    /// panel): it stays.
    holds: Box<dyn Fn() -> bool>,
}

impl Hider {
    /// `window`'s bar hiding as `mode` says (none for [`Hide::Never`]), at
    /// rest at `rest` along the screen's top or bottom; `holds` says when
    /// something of the bar's is open.
    pub fn new(
        ui: &Rc<Ui>,
        window: &Window,
        mode: Hide,
        top: bool,
        rest: RECT,
        holds: impl Fn() -> bool + 'static,
    ) -> Result<Option<Self>> {
        if mode == Hide::Never {
            return Ok(None);
        }
        let props = ui.compositor().CreatePropertySet()?;
        props.InsertScalar(&HSTRING::from("y"), 0.0)?;
        let slide = ui.motion().expression(
            "Matrix4x4.CreateTranslation(Vector3(0, p.y, 0))",
            &[("p", &props.cast()?)],
        )?;
        window
            .root()
            .StartAnimation(&HSTRING::from("TransformMatrix"), &slide)?;
        let me = Self(Rc::new(Inner {
            ui: Rc::downgrade(ui),
            window: window.downgrade(),
            mode,
            top,
            rest,
            props,
            hidden: Cell::new(false),
            over: Cell::new(false),
            covered: Cell::new(false),
            asking: Cell::new(false),
            waiting: Cell::new(0),
            holds: Box::new(holds),
        }));
        if mode == Hide::Smart {
            watch(&me);
            check_front();
        } else {
            // Hidden from the start, as Windows' hidden taskbar is.
            me.wait();
        }
        Ok(Some(me))
    }

    /// Whether it is hidden now (tests).
    pub fn hidden(&self) -> bool {
        self.0.hidden.get()
    }

    /// The pointer is over the bar: a hidden bar comes back.
    pub fn pointer_in(&self) {
        let me = &self.0;
        me.over.set(true);
        if me.hidden.get() {
            if let Err(e) = self.show() {
                crate::log::error("bar", &e);
            }
        }
    }

    /// The pointer left the bar: it hides after [`DELAY`] if it should.
    pub fn pointer_out(&self) {
        self.0.over.set(false);
        self.wait();
    }

    /// An app asks for attention (a window flashing), or none does: a
    /// hidden bar comes out until then, then hides after [`DELAY`].
    pub fn set_asking(&self, asking: bool) {
        let me = &self.0;
        if me.asking.replace(asking) == asking {
            return;
        }
        if !asking {
            self.wait();
        } else if me.hidden.get() {
            if let Err(e) = self.show() {
                crate::log::error("bar", &e);
            }
        }
    }

    /// Smart: a window in front reaches under the bar, or no longer.
    fn set_covered(&self, covered: bool) {
        let me = &self.0;
        if me.covered.replace(covered) == covered {
            return;
        }
        if covered {
            self.wait();
        } else if me.hidden.get() {
            if let Err(e) = self.show() {
                crate::log::error("bar", &e);
            }
        }
    }

    /// Whether the look keeps it hidden now.
    fn wants_hidden(&self) -> bool {
        match self.0.mode {
            Hide::Never => false,
            Hide::Always => true,
            Hide::Smart => self.0.covered.get(),
        }
    }

    /// Hides it after [`DELAY`], if it still should then.
    fn wait(&self) {
        let me = &self.0;
        let Some(ui) = me.ui.upgrade() else {
            return;
        };
        let n = me.waiting.get() + 1;
        me.waiting.set(n);
        let weak = Rc::downgrade(&self.0);
        let armed = ui.after(DELAY, move || {
            let Some(me) = weak.upgrade() else {
                return;
            };
            if me.waiting.get() != n || me.hidden.get() {
                return;
            }
            let me = Hider(me);
            if !me.wants_hidden() {
                return;
            }
            if me.0.over.get() || me.0.asking.get() {
                // Asked again when that ends.
                return;
            }
            if (me.0.holds)() {
                // Asked again later: what holds it says nothing when it
                // ends.
                me.wait();
                return;
            }
            if let Err(e) = me.hide() {
                crate::log::error("bar", &e);
            }
        });
        if let Err(e) = armed {
            crate::log::error("bar", &e);
        }
    }

    /// Slides off its edge, then only [`REVEAL`] pixels of the window are
    /// left there.
    fn hide(&self) -> Result<()> {
        let me = &self.0;
        let (Some(ui), Some(window)) = (me.ui.upgrade(), me.window.upgrade()) else {
            return Ok(());
        };
        me.hidden.set(true);
        let deep = (me.rest.bottom - me.rest.top) as f32 / window.scale();
        let to = if me.top { -deep } else { deep };
        let (away, left) = self.away();
        let go = move |window: &Window| {
            window.leave_only(Some(left));
            window.set_bounds(away);
        };
        let motion = ui.motion();
        let y = HSTRING::from("y");
        if motion.reduced() {
            me.props.InsertScalar(&y, to)?;
            go(&window);
            return Ok(());
        }
        let spring = motion.spring(SPRING, None, to)?;
        let (props, weak, w) = (me.props.clone(), Rc::downgrade(&self.0), window.downgrade());
        motion.batch(
            move || props.StartAnimation(&y, &spring),
            move || {
                // Still hiding: the window goes too.
                let (Some(me), Some(window)) = (weak.upgrade(), w.upgrade()) else {
                    return;
                };
                if me.hidden.get() {
                    go(&window);
                }
            },
        )
    }

    /// Comes back at once to its place and slides in.
    fn show(&self) -> Result<()> {
        let me = &self.0;
        let (Some(ui), Some(window)) = (me.ui.upgrade(), me.window.upgrade()) else {
            return Ok(());
        };
        me.hidden.set(false);
        window.set_bounds(me.rest);
        window.leave_only(None);
        let motion = ui.motion();
        let y = HSTRING::from("y");
        if motion.reduced() {
            me.props.StopAnimation(&y)?;
            return me.props.InsertScalar(&y, 0.0);
        }
        me.props
            .StartAnimation(&y, &motion.spring(SPRING, None, 0.0)?)
    }

    /// Where the hidden window waits, and what is left of it.
    fn away(&self) -> (RECT, RECT) {
        let (rest, top) = (self.0.rest, self.0.top);
        away_at(rest, top, edge_of(rest, top))
    }
}

/// Where the hidden window of a bar resting at `rest` waits: along its
/// screen's edge, which is at `edge`; and what is left of it, from its
/// corner: [`REVEAL`] pixels along that edge.
fn away_at(rest: RECT, top: bool, edge: i32) -> (RECT, RECT) {
    let (wide, deep) = (rest.right - rest.left, rest.bottom - rest.top);
    let left = |top: i32, bottom: i32| RECT {
        left: 0,
        top,
        right: wide,
        bottom,
    };
    if top {
        let window = RECT {
            top: edge,
            bottom: edge + deep,
            ..rest
        };
        (window, left(0, REVEAL))
    } else {
        let window = RECT {
            top: edge - deep,
            bottom: edge,
            ..rest
        };
        (window, left(deep - REVEAL, deep))
    }
}

/// The screen's edge a bar resting at `r` lies along: the top or bottom of
/// the screen it is on.
fn edge_of(r: RECT, top: bool) -> i32 {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries with a buffer of the right size.
    let ok = unsafe {
        let monitor = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    match (ok, top) {
        (true, true) => info.rcMonitor.top,
        (true, false) => info.rcMonitor.bottom,
        (false, true) => r.top,
        (false, false) => r.bottom,
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(window) = self.window.upgrade() {
            let root = window.root();
            let _ = root.StopAnimation(&HSTRING::from("TransformMatrix"));
            let _ = root.SetTransformMatrix(Matrix4x4::translation(0.0, 0.0, 0.0));
            window.leave_only(None);
        }
        unwatch_if_none();
    }
}

// ------------------------------------------------ the window in front

/// Whether a window whose frame is `front` (none: minimised) covers a bar
/// resting at `bar`.
pub fn covers(bar: RECT, front: Option<RECT>) -> bool {
    front.is_some_and(|f| {
        f.left < f.right
            && f.top < f.bottom
            && f.left < bar.right
            && bar.left < f.right
            && f.top < bar.bottom
            && bar.top < f.bottom
    })
}

/// What is in front, for smart hiding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Front {
    /// A window of an app the bar shows: its frame, none while minimised.
    App(Option<RECT>),
    Desktop,
    /// Anything else: Search, a flyout, a menu.
    Other,
}

thread_local! {
    /// The smart hiders, weakly.
    static WATCHED: RefCell<Vec<Weak<Inner>>> = RefCell::default();
    /// Windows' hooks while any is watched.
    static HOOKS: RefCell<Vec<isize>> = RefCell::default();
    /// A check of the window in front is waiting.
    static PENDING: Cell<bool> = const { Cell::new(false) };
}

fn watch(hider: &Hider) {
    WATCHED.with(|w| w.borrow_mut().push(Rc::downgrade(&hider.0)));
    HOOKS.with(|hooks| {
        let mut hooks = hooks.borrow_mut();
        if !hooks.is_empty() {
            return;
        }
        // The bar's own moves would only be told to itself.
        let others = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        for (event, flags) in [
            (EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT),
            (EVENT_SYSTEM_MOVESIZEEND, WINEVENT_OUTOFCONTEXT),
            (EVENT_OBJECT_LOCATIONCHANGE, others),
        ] {
            // SAFETY: out of context: delivered through this thread's
            // message loop; undone in `unwatch_if_none`.
            let hook = unsafe { SetWinEventHook(event, event, None, Some(on_event), 0, 0, flags) };
            if !hook.is_invalid() {
                hooks.push(hook.0 as isize);
            }
        }
    });
}

/// The hooks go with the last smart hider.
fn unwatch_if_none() {
    let none = WATCHED
        .try_with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|h| h.strong_count() > 0);
            w.is_empty()
        })
        .unwrap_or(true);
    if !none {
        return;
    }
    let _ = HOOKS.try_with(|hooks| {
        for hook in hooks.borrow_mut().drain(..) {
            // SAFETY: a hook this thread set.
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(hook as *mut _));
            }
        }
    });
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if event == EVENT_OBJECT_LOCATIONCHANGE {
        // The window in front moving only, taken every `SETTLE` at most.
        if object != OBJID_WINDOW.0 || hwnd.0 as isize != tracker::front() {
            return;
        }
        if PENDING.with(|p| p.replace(true)) {
            return;
        }
        let ui = WATCHED.with(|w| {
            w.borrow()
                .iter()
                .find_map(Weak::upgrade)
                .and_then(|h| h.ui.upgrade())
        });
        match ui {
            Some(ui) => {
                let armed = ui.after(SETTLE, || {
                    PENDING.with(|p| p.set(false));
                    check_front();
                });
                if armed.is_err() {
                    PENDING.with(|p| p.set(false));
                }
            }
            None => PENDING.with(|p| p.set(false)),
        }
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        tracker::came_to_front(hwnd.0 as isize);
    }
    // It may come while VANTA is in one of its own calls to Windows.
    if let Some(ui) = Ui::current() {
        let _ = ui.after(Duration::ZERO, check_front);
    }
}

/// What is in front now.
fn front() -> Front {
    // SAFETY: plain queries on a window that may be gone (they then fail).
    unsafe {
        let hwnd = HWND(tracker::front() as *mut _);
        if hwnd.is_invalid() {
            return Front::Other;
        }
        let mut name = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut name).max(0) as usize;
        let class = String::from_utf16_lossy(&name[..n]);
        if class == "Progman" || class == "WorkerW" {
            return Front::Desktop;
        }
        let shown =
            super::bar::tasks().is_some_and(|m| m.windows().any(|w| w.hwnd == hwnd.0 as isize));
        if !shown {
            return Front::Other;
        }
        if IsIconic(hwnd).as_bool() {
            return Front::App(None);
        }
        let mut r = RECT::default();
        let got = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::addr_of_mut!(r).cast(),
            std::mem::size_of::<RECT>() as u32,
        );
        Front::App(got.ok().map(|()| r))
    }
}

/// Every smart hider takes what is in front now.
pub fn check_front() {
    let front = front();
    let hiders: Vec<Hider> = WATCHED.with(|w| {
        w.borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .map(Hider)
            .collect()
    });
    for h in hiders {
        match front {
            Front::App(frame) => h.set_covered(covers(h.0.rest, frame)),
            Front::Desktop => h.set_covered(false),
            Front::Other => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn a_window_covers_the_bar_only_when_its_frame_reaches_into_it() {
        let bar = rect(0, 1020, 1920, 1080);
        // Maximised beside the bar: ends at its edge.
        assert!(!covers(bar, Some(rect(0, 0, 1920, 1020))));
        // One pixel into it.
        assert!(covers(bar, Some(rect(100, 300, 900, 1021))));
        // Minimised, or on another screen.
        assert!(!covers(bar, None));
        assert!(!covers(bar, Some(rect(1920, 0, 3840, 1080))));
        // Nothing.
        assert!(!covers(bar, Some(rect(5, 5, 5, 5))));
    }

    #[test]
    fn a_hidden_bar_s_window_stays_on_its_own_screen() {
        // Along the foot of a screen with another one under it.
        let rest = rect(0, 1392, 2560, 1440);
        let (window, left) = away_at(rest, false, 1440);
        assert_eq!(window, rest);
        assert_eq!(left, rect(0, 46, 2560, 48));
        // Floating: to the edge, where the pointer looks for it.
        let (window, left) = away_at(rect(12, 1380, 2548, 1428), false, 1440);
        assert_eq!(window, rect(12, 1392, 2548, 1440));
        assert_eq!(left, rect(0, 46, 2536, 48));
        // At the top of the screen below.
        let (window, left) = away_at(rect(0, 1440, 1920, 1488), true, 1440);
        assert_eq!(window, rect(0, 1440, 1920, 1488));
        assert_eq!(left, rect(0, 0, 1920, 2));
    }

    #[test]
    fn the_springs_are_muelle_s() {
        assert!((SPRING.omega() - 36.0).abs() < 1e-3);
        assert!((super::super::bar_magnify::SPRING.omega() - 28.0).abs() < 1e-3);
    }
}
