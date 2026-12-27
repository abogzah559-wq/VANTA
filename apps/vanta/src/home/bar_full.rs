//! The bar out of the way of a window that fills its screen (`04` S1.10):
//! a video, a game in a borderless or an exclusive window, a remote
//! desktop.
//!
//! As Muelle's dock and top bar (`apps/dock/src/app/visibility.rs`,
//! `update_fullscreen`, MIT): a screen's bar hides while the window in
//! front fills that screen, by what it shows and not as a maximised window
//! does (`tracker::foreground_is_fullscreen`, Muelle's), and comes back
//! when it no longer does; hidden and shown without taking the focus. The
//! screen is the one the window is on now, as Windows measures it now: a
//! game in exclusive mode at a lower resolution makes it smaller. A bar
//! made meanwhile is not shown. As Muelle's, a bar that hides closes the
//! app's windows it showed over itself at once and lets go of a press or
//! a drag, which would end over the window in front (Windows ends the
//! hover itself).
//!
//! It is asked when Windows says that a window filling a screen opened or
//! closed (the AppBar notice `ABN_FULLSCREENAPP`; every bar is an AppBar,
//! holding a strip only when it never hides) and when the apps' model
//! changes, at once when another window comes to the front. Muelle also
//! asks when the window in front moves, and every 3 s while hidden: `01`
//! §5 has no polling, and a hook on every move would wake VANTA at each
//! move of the mouse.
//!
//! Windows sends that notice only to an AppBar that it had told of the
//! beginning. A bar made while a window fills the screen is told nothing
//! when that ends in place, so [`hear`] listens to that one window's own
//! moves until then.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_shell::tracker;
use vanta_ui::window::{WeakWindow, Window};
use vanta_ui::Ui;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTONULL,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, SendMessageW, EVENT_OBJECT_LOCATIONCHANGE, OBJID_WINDOW,
    WINEVENT_OUTOFCONTEXT, WM_CANCELMODE,
};

use super::bar_previews::Previews;

/// Where a bar keeps the app's windows it shows over itself.
type Held = RefCell<Option<Previews>>;
/// A bar's window and those windows.
type Bar = (WeakWindow, Weak<Held>);

thread_local! {
    /// The bars, weakly: each goes with its window.
    static BARS: RefCell<Vec<Bar>> = RefCell::default();
    /// Hears the window that filled a screen when a surface of VANTA's was
    /// made there.
    static HEARD: RefCell<Option<Heard>> = const { RefCell::new(None) };
    /// It moved, and that is looked at on the next turn of the loop.
    static PENDING: Cell<bool> = const { Cell::new(false) };
}

struct Heard(HWINEVENTHOOK);

impl Drop for Heard {
    fn drop(&mut self) {
        // SAFETY: a hook this thread set.
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

/// Hears the window in front move while it fills a screen, for a surface
/// made meanwhile: that window's thread alone, nothing else of the PC.
pub fn hear() {
    if filled().is_none() {
        return;
    }
    // SAFETY: plain queries, and a hook that is out of context (nothing is
    // loaded into the other program): it comes through this thread's loop.
    let hook = unsafe {
        let mut pid = 0;
        let front = HWND(tracker::front() as *mut _);
        let thread = GetWindowThreadProcessId(front, Some(&mut pid));
        if thread == 0 {
            return;
        }
        SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(moved),
            pid,
            thread,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if !hook.is_invalid() {
        HEARD.with(|h| *h.borrow_mut() = Some(Heard(hook)));
    }
}

unsafe extern "system" fn moved(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // The pointer and the caret are told of too.
    if object != OBJID_WINDOW.0 || PENDING.with(|p| p.replace(true)) {
        return;
    }
    // It may come while VANTA is in one of its own calls to Windows.
    let later = Ui::current().map(|ui| {
        ui.after(Duration::ZERO, || {
            PENDING.with(|p| p.set(false));
            check();
            super::clock_free::covered();
        })
    });
    if !matches!(later, Some(Ok(_))) {
        PENDING.with(|p| p.set(false));
    }
}

/// Follows the bar in `window`, with the app's windows it shows in
/// `previews`; whether it may show now (not over a window filling its
/// screen).
pub fn follow(window: &Window, previews: &Rc<Held>) -> bool {
    BARS.with(|b| {
        let mut b = b.borrow_mut();
        b.retain(|(w, _)| w.upgrade().is_some());
        b.push((window.downgrade(), Rc::downgrade(previews)));
    });
    let covered = window
        .hwnd()
        .is_some_and(|hwnd| covers(hwnd.0 as isize, filled()));
    if covered {
        hear();
    }
    !covered
}

/// Each bar hides while the window in front fills its screen, and comes
/// back when it no longer does, never taking the focus.
pub fn check() {
    let filled = filled();
    if filled.is_none() {
        // From here on Windows tells of the next one.
        HEARD.with(|h| h.borrow_mut().take());
    }
    let bars: Vec<(Window, Option<Rc<Held>>)> = BARS.with(|b| {
        let mut b = b.borrow_mut();
        b.retain(|(w, _)| w.upgrade().is_some());
        b.iter()
            .filter_map(|(w, p)| w.upgrade().map(|w| (w, p.upgrade())))
            .collect()
    });
    for (window, previews) in bars {
        let Some(hwnd) = window.hwnd() else {
            continue;
        };
        let covered = covers(hwnd.0 as isize, filled);
        if covered && window.visible() {
            if let Some(p) = previews.as_ref().and_then(|p| p.borrow().clone()) {
                p.close();
            }
            // SAFETY: a message to this thread's own window: Windows takes
            // its capture back, and a press on it is let go of.
            unsafe {
                SendMessageW(hwnd, WM_CANCELMODE, None, None);
            }
            window.hide();
        } else if !covered && !window.visible() {
            window.show(false);
        }
    }
}

/// The screen (its `HMONITOR`) that the window in front fills now, if it
/// fills one.
#[must_use]
pub fn filled() -> Option<isize> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries with a buffer of the right size; a window gone
    // meanwhile makes them fail.
    let monitor = unsafe {
        let front = HWND(tracker::front() as *mut _);
        if front.is_invalid() {
            return None;
        }
        let monitor = MonitorFromWindow(front, MONITOR_DEFAULTTONULL);
        if monitor.is_invalid() || !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        monitor
    };
    tracker::foreground_is_fullscreen(info.rcMonitor).then_some(monitor.0 as isize)
}

/// Whether the bar's window `hwnd` lies on the screen `filled` (as
/// [`filled`] gives it).
#[must_use]
pub fn covers(hwnd: isize, filled: Option<isize>) -> bool {
    filled.is_some_and(|screen| {
        // SAFETY: a plain query on one of our windows.
        let on = unsafe { MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST) };
        on.0 as isize == screen
    })
}
