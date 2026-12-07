//! Windows that stick to the screen's edges and to each other while they
//! are dragged or resized.
//!
//! Nothing is loaded into any app. While a window is being moved (Windows
//! says when that starts and ends), VANTA watches the pointer; when an edge
//! of the window comes within reach of a line it can stick to, the pointer
//! itself is held where the edge meets the line, so the app places its own
//! window exactly there. The pointer's true travel is kept apart, and once
//! it has gone past the reach the window lets go. Holding Alt places a
//! window freely.
//!
//! A mouse tells how far it moved; a pen, a tablet or a remote session
//! tells where the pointer is. Which of the two is told by Windows' raw
//! input, listened to only while a window is dragged, and the pointer's
//! true travel is kept accordingly. Until it is known nothing is held.

#![allow(unsafe_code)]

use crate::lock_ext::LockSafe;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

/// What a dragged window sticks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Nothing: Windows' own behaviour.
    #[default]
    Off,
    /// The edges of the screen (its work area, beside the taskbar).
    Edges,
    /// The screen's edges and the other windows'.
    Windows,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub mode: Mode,
}

/// How near an edge must come to a line to stick, at 100% scale.
const REACH: i32 = 14;

/// A rectangle on the screen, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// A line an edge can stick to: where it is, and from where to where it
/// runs along the other axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Line {
    at: i32,
    from: i32,
    to: i32,
}

/// The lines around a dragged window: upright ones (at an x) and level
/// ones (at a y).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Lines {
    upright: Vec<Line>,
    level: Vec<Line>,
}

impl Lines {
    /// Every edge of `r` is a line, as long as the edge itself.
    fn add(&mut self, r: Rect) {
        for at in [r.left, r.right] {
            self.upright.push(Line {
                at,
                from: r.top,
                to: r.bottom,
            });
        }
        for at in [r.top, r.bottom] {
            self.level.push(Line {
                at,
                from: r.left,
                to: r.right,
            });
        }
    }
}

/// Which edges of the window follow the pointer: all four when it is
/// moved, one or two when it is resized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Edges {
    left: bool,
    top: bool,
    right: bool,
    bottom: bool,
}

impl Edges {
    const ALL: Edges = Edges {
        left: true,
        top: true,
        right: true,
        bottom: true,
    };
}

/// The nearest pull within `reach` of the edges at `a` and `b` (those of
/// them that move) to a line that runs beside the window's `from..to`.
fn nearest(lines: &[Line], edges: [(i32, bool); 2], (from, to): (i32, i32), reach: i32) -> i32 {
    let mut best: Option<i32> = None;
    for line in lines {
        // Only a line the window is beside: not one far along the axis.
        if to < line.from - reach || from > line.to + reach {
            continue;
        }
        for (edge, moves) in edges {
            let d = line.at - edge;
            if moves && d.abs() <= reach && best.is_none_or(|b| d.abs() < b.abs()) {
                best = Some(d);
            }
        }
    }
    best.unwrap_or(0)
}

/// How far `rect` should be pulled, across and down, for one of its moving
/// edges to meet a line (0: nothing within reach).
fn pull(rect: Rect, moving: Edges, lines: &Lines, reach: i32) -> (i32, i32) {
    (
        nearest(
            &lines.upright,
            [(rect.left, moving.left), (rect.right, moving.right)],
            (rect.top, rect.bottom),
            reach,
        ),
        nearest(
            &lines.level,
            [(rect.top, moving.top), (rect.bottom, moving.bottom)],
            (rect.left, rect.right),
            reach,
        ),
    )
}

fn path() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join("window-snap.json"))
}

fn load() -> Saved {
    path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

static NOW: Mutex<Option<Saved>> = Mutex::new(None);
/// Counts every change of the choice; the page reads it again after a
/// "Reset everything".
static EPOCH: AtomicU32 = AtomicU32::new(0);

/// What is chosen now.
pub fn current() -> Saved {
    NOW.lock_safe().get_or_insert_with(load).clone()
}

pub fn epoch() -> u32 {
    EPOCH.load(Ordering::Relaxed)
}

/// Saves the choice; it holds from the next window that is dragged.
pub fn set(saved: &Saved) {
    if let Some(p) = path() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec_pretty(saved) {
            let _ = tzt_core::settings::write_whole(p, b);
        }
    }
    *NOW.lock_safe() = Some(saved.clone());
    EPOCH.fetch_add(1, Ordering::Relaxed);
    start();
}

/// Windows' own behaviour back ("Reset everything").
pub fn reset() {
    if current() != Saved::default() {
        set(&Saved::default());
    }
}

/// On VANTA's start, and when a mode is chosen: the thread that watches
/// for windows being dragged, once (and only once something is chosen).
pub fn start() {
    #[cfg(windows)]
    {
        static STARTED: std::sync::Once = std::sync::Once::new();
        if current().mode == Mode::Off {
            return;
        }
        STARTED.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("window-snap".into())
                .spawn(win::run);
        });
    }
}

#[cfg(windows)]
mod win {
    use super::{current, pull, Edges, Lines, Mode, Rect, REACH};
    use std::cell::RefCell;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_MENU};
    use windows::Win32::UI::Input::{
        GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
        RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DispatchMessageW, EnumWindows, GetCursorPos, GetMessageW,
        GetWindowLongW, IsIconic, IsWindowVisible, IsZoomed, SendMessageTimeoutW, SetCursorPos,
        SetWindowsHookExW, UnhookWindowsHookEx, EVENT_SYSTEM_MOVESIZEEND,
        EVENT_SYSTEM_MOVESIZESTART, GWL_EXSTYLE, HHOOK, HWND_MESSAGE, LLMHF_INJECTED, MSG,
        MSLLHOOKSTRUCT, SMTO_ABORTIFHUNG, WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE,
        WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_INPUT, WM_MOUSEMOVE, WM_NCHITTEST,
        WS_EX_TOOLWINDOW,
    };

    /// A window being dragged, as the watching thread knows it.
    struct Drag {
        window: HWND,
        moving: Edges,
        lines: Lines,
        reach: i32,
        hook: HHOOK,
        /// Where the pointer was left: where it came, or where it was held.
        last: POINT,
        /// Where the pointer would be had it never been held.
        free: POINT,
        /// Whether what moves the pointer tells where it is (a pen, a
        /// remote session) and not how far it moved (a mouse). `None`:
        /// not known yet.
        absolute: Option<bool>,
    }

    /// Asks Windows for the mouse's raw input at `window` (a window of
    /// this thread, seen by nobody), or stops asking.
    fn listen(window: HWND, on: bool) {
        let device = RAWINPUTDEVICE {
            // The generic desktop page's mouse.
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
            hwndTarget: if on { window } else { HWND::default() },
        };
        // SAFETY: one device description of the size given.
        unsafe {
            let _ =
                RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        }
    }

    /// One piece of raw input: whether it tells where the pointer is.
    fn raw_input(handle: LPARAM) {
        let mut input = RAWINPUT::default();
        let mut size = std::mem::size_of::<RAWINPUT>() as u32;
        // SAFETY: a live out value of the size given.
        let got = unsafe {
            GetRawInputData(
                HRAWINPUT(handle.0 as *mut std::ffi::c_void),
                RID_INPUT,
                Some((&raw mut input).cast()),
                &mut size,
                std::mem::size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        // 0: a mouse.
        if got == u32::MAX || got == 0 || input.header.dwType != 0 {
            return;
        }
        // SAFETY: the header says this is the mouse's part.
        let flags = unsafe { input.data.mouse.usFlags };
        // MOUSE_MOVE_ABSOLUTE.
        let absolute = flags.0 & 1 != 0;
        DRAG.with(|d| {
            if let Some(drag) = d.borrow_mut().as_mut() {
                drag.absolute = Some(absolute);
            }
        });
    }

    thread_local! {
        static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
        /// This thread's own window, for raw input.
        static LISTENER: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    }

    /// The window as it is seen: without the unseen band Windows keeps
    /// round it for resizing.
    fn seen_rect(h: HWND) -> Option<Rect> {
        let mut r = RECT::default();
        // SAFETY: a live out value of the size given.
        unsafe {
            DwmGetWindowAttribute(
                h,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut r).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
            .ok()?;
        }
        (r.right > r.left && r.bottom > r.top).then_some(Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        })
    }

    /// Which edges follow the pointer, from where on the window it was
    /// pressed (as the window itself says). `None`: neither a move by the
    /// title bar nor a resize by an edge.
    fn moving_edges(h: HWND, at: POINT) -> Option<Edges> {
        let mut hit = 0usize;
        let place = ((at.y as u16 as u32) << 16 | (at.x as u16 as u32)) as isize;
        // SAFETY: a question to the window, given up on if it doesn't
        // answer at once.
        let answered = unsafe {
            crate::counters::count("windows: broadcast");
            SendMessageTimeoutW(
                h,
                WM_NCHITTEST,
                WPARAM(0),
                LPARAM(place),
                SMTO_ABORTIFHUNG,
                60,
                Some(&mut hit),
            )
        };
        if answered.0 == 0 {
            return None;
        }
        let none = Edges {
            left: false,
            top: false,
            right: false,
            bottom: false,
        };
        // HTCAPTION, then HTLEFT … HTBOTTOMRIGHT.
        Some(match hit as u32 {
            2 => Edges::ALL,
            10 => Edges { left: true, ..none },
            11 => Edges {
                right: true,
                ..none
            },
            12 => Edges { top: true, ..none },
            13 => Edges {
                top: true,
                left: true,
                ..none
            },
            14 => Edges {
                top: true,
                right: true,
                ..none
            },
            15 => Edges {
                bottom: true,
                ..none
            },
            16 => Edges {
                bottom: true,
                left: true,
                ..none
            },
            17 => Edges {
                bottom: true,
                right: true,
                ..none
            },
            _ => return None,
        })
    }

    /// The lines round `window`: every screen's work area, and (when asked)
    /// every other window that is open and seen.
    fn lines_for(window: HWND, others: bool) -> Lines {
        struct Walk {
            lines: Lines,
            window: HWND,
        }
        unsafe extern "system" fn screen(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
            // SAFETY: `l` is the Walk below, alive for the walk.
            let walk = unsafe { &mut *(l.0 as *mut Walk) };
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: a monitor from the walk and a live out value.
            if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
                let w = info.rcWork;
                walk.lines.add(Rect {
                    left: w.left,
                    top: w.top,
                    right: w.right,
                    bottom: w.bottom,
                });
            }
            true.into()
        }
        unsafe extern "system" fn other(h: HWND, l: LPARAM) -> BOOL {
            // SAFETY: `l` is the Walk below, alive for the walk.
            let walk = unsafe { &mut *(l.0 as *mut Walk) };
            if h == walk.window {
                return true.into();
            }
            // SAFETY: plain questions about a window from the walk.
            unsafe {
                if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || IsZoomed(h).as_bool() {
                    return true.into();
                }
                if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                    return true.into();
                }
                // Hidden by Windows itself (another desktop, a suspended
                // app).
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(
                    h,
                    DWMWA_CLOAKED,
                    (&raw mut cloaked).cast(),
                    std::mem::size_of::<u32>() as u32,
                );
                if cloaked != 0 {
                    return true.into();
                }
            }
            if let Some(r) = seen_rect(h) {
                // Not slivers (a tooltip, a floating button).
                if r.right - r.left >= 120 && r.bottom - r.top >= 80 {
                    walk.lines.add(r);
                }
            }
            true.into()
        }
        let mut walk = Walk {
            lines: Lines::default(),
            window,
        };
        let l = LPARAM(&raw mut walk as isize);
        // SAFETY: the callbacks only touch `walk`, alive for the calls.
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(screen), l);
            if others {
                let _ = EnumWindows(Some(other), l);
            }
        }
        walk.lines
    }

    fn end_drag() {
        if let Some(drag) = DRAG.with(|d| d.borrow_mut().take()) {
            listen(HWND::default(), false);
            // SAFETY: the hook this thread set.
            unsafe {
                let _ = UnhookWindowsHookEx(drag.hook);
            }
        }
    }

    unsafe extern "system" fn move_size(
        _hook: HWINEVENTHOOK,
        event: u32,
        window: HWND,
        _object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        let _ = std::panic::catch_unwind(|| {
            end_drag();
            if event != EVENT_SYSTEM_MOVESIZESTART {
                return;
            }
            let mode = current().mode;
            if mode == Mode::Off {
                return;
            }
            let mut at = POINT::default();
            // SAFETY: a live out value.
            if unsafe { GetCursorPos(&mut at) }.is_err() {
                return;
            }
            let Some(moving) = moving_edges(window, at) else {
                return;
            };
            // SAFETY: a plain question about the window.
            let dpi = unsafe { GetDpiForWindow(window) }.max(96) as i32;
            let lines = lines_for(window, mode == Mode::Windows);
            // SAFETY: a hook of this program's own, called on this thread
            // (it runs the message loop below) and taken away when the drag
            // ends.
            let Ok(hook) = (unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(pointer), None, 0) })
            else {
                return;
            };
            listen(
                HWND(LISTENER.with(std::cell::Cell::get) as *mut std::ffi::c_void),
                true,
            );
            DRAG.with(|d| {
                *d.borrow_mut() = Some(Drag {
                    window,
                    moving,
                    lines,
                    reach: REACH * dpi / 96,
                    hook,
                    last: at,
                    free: at,
                    absolute: None,
                });
            });
        });
    }

    /// Where the pointer should be for this move of it, if not where it
    /// came (`None`: let it through).
    fn held(drag: &mut Drag, came: POINT, injected: bool) -> Option<POINT> {
        // The pointer being put where it was held comes back through here.
        if injected && came.x == drag.last.x && came.y == drag.last.y {
            return None;
        }
        match drag.absolute {
            // Not known yet how the pointer is moved: nothing is held.
            None => {
                drag.last = came;
                drag.free = came;
                return None;
            }
            Some(true) => drag.free = came,
            Some(false) => {
                drag.free.x += came.x - drag.last.x;
                drag.free.y += came.y - drag.last.y;
            }
        }
        let now = seen_rect(drag.window)?;
        // Where the window will be for the free pointer: its moving edges
        // keep their distance from the pointer.
        let (dx, dy) = (drag.free.x - drag.last.x, drag.free.y - drag.last.y);
        let m = drag.moving;
        let will = Rect {
            left: now.left + if m.left { dx } else { 0 },
            top: now.top + if m.top { dy } else { 0 },
            right: now.right + if m.right { dx } else { 0 },
            bottom: now.bottom + if m.bottom { dy } else { 0 },
        };
        // SAFETY: a plain question about the keyboard.
        let alt = unsafe { GetAsyncKeyState(i32::from(VK_MENU.0)) } < 0;
        let (px, py) = if alt {
            (0, 0)
        } else {
            pull(will, m, &drag.lines, drag.reach)
        };
        let want = POINT {
            x: drag.free.x + px,
            y: drag.free.y + py,
        };
        drag.last = want;
        (want.x != came.x || want.y != came.y).then_some(want)
    }

    unsafe extern "system" fn pointer(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code == 0 && w.0 as u32 == WM_MOUSEMOVE && l.0 != 0 {
            // SAFETY: for WH_MOUSE_LL, `l` points at this structure.
            let info = unsafe { *(l.0 as *const MSLLHOOKSTRUCT) };
            let injected = info.flags & LLMHF_INJECTED != 0;
            let want = std::panic::catch_unwind(|| {
                DRAG.with(|d| {
                    d.borrow_mut()
                        .as_mut()
                        .and_then(|drag| held(drag, info.pt, injected))
                })
            })
            .unwrap_or(None);
            if let Some(want) = want {
                // SAFETY: moves the pointer; this move of it is not passed
                // on.
                unsafe {
                    let _ = SetCursorPos(want.x, want.y);
                }
                return LRESULT(1);
            }
        }
        // SAFETY: passes the call on, as every hook must.
        unsafe { CallNextHookEx(None, code, w, l) }
    }

    pub(super) fn run() {
        // SAFETY: the callback is a plain function that lives as long as
        // the program; it is called on this thread, from the loop below.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_MOVESIZESTART,
                EVENT_SYSTEM_MOVESIZEEND,
                None,
                Some(move_size),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_invalid() {
            return;
        }
        // SAFETY: a message-only window of a class Windows has ready, on
        // this thread.
        let listener = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::w!("Static"),
                None,
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        };
        if let Ok(listener) = listener {
            LISTENER.with(|l| l.set(listener.0 as isize));
        }
        let mut msg = MSG::default();
        // SAFETY: this thread's own message loop, for as long as VANTA
        // runs.
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_INPUT {
                    let _ = std::panic::catch_unwind(|| raw_input(msg.lParam));
                }
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Lines {
        let mut lines = Lines::default();
        lines.add(Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        });
        lines
    }

    #[test]
    fn a_moved_window_is_pulled_to_the_screens_edge() {
        let r = Rect {
            left: 9,
            top: 200,
            right: 809,
            bottom: 700,
        };
        assert_eq!(pull(r, Edges::ALL, &screen(), 14), (-9, 0));
        let r = Rect {
            left: 1125,
            top: 446,
            right: 1925,
            bottom: 1046,
        };
        assert_eq!(pull(r, Edges::ALL, &screen(), 14), (-5, -6));
    }

    #[test]
    fn out_of_reach_nothing_pulls() {
        let r = Rect {
            left: 40,
            top: 200,
            right: 840,
            bottom: 700,
        };
        assert_eq!(pull(r, Edges::ALL, &screen(), 14), (0, 0));
    }

    #[test]
    fn only_the_edge_being_resized_is_pulled() {
        let r = Rect {
            left: 6,
            top: 200,
            right: 1910,
            bottom: 700,
        };
        let right = Edges {
            left: false,
            top: false,
            right: true,
            bottom: false,
        };
        assert_eq!(pull(r, right, &screen(), 14), (10, 0));
    }

    #[test]
    fn a_window_far_along_does_not_pull() {
        let mut lines = Lines::default();
        // Another window, well below the dragged one.
        lines.add(Rect {
            left: 500,
            top: 800,
            right: 900,
            bottom: 1000,
        });
        let r = Rect {
            left: 905,
            top: 100,
            right: 1300,
            bottom: 400,
        };
        assert_eq!(pull(r, Edges::ALL, &lines, 14), (0, 0));
        // Beside it, its right edge pulls the dragged window's left one.
        let r = Rect {
            left: 905,
            top: 700,
            right: 1300,
            bottom: 900,
        };
        assert_eq!(pull(r, Edges::ALL, &lines, 14), (-5, 0));
    }

    #[test]
    fn the_nearest_line_wins() {
        let mut lines = screen();
        lines.add(Rect {
            left: 4,
            top: 0,
            right: 300,
            bottom: 1040,
        });
        let r = Rect {
            left: 7,
            top: 200,
            right: 200,
            bottom: 700,
        };
        assert_eq!(pull(r, Edges::ALL, &lines, 14).0, -3);
    }

    fn rect() -> impl proptest::strategy::Strategy<Value = Rect> {
        use proptest::prelude::*;
        (-3000i32..3000, -3000i32..3000, 1i32..2500, 1i32..2500).prop_map(|(left, top, w, h)| {
            Rect {
                left,
                top,
                right: left + w,
                bottom: top + h,
            }
        })
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        /// A window is never pulled further than the reach, an edge that
        /// does not move pulls nothing, and a window that has been pulled
        /// sits on a line and is not pulled again.
        #[test]
        fn a_pull_is_short_lands_on_a_line_and_is_not_repeated(
            r in rect(),
            others in proptest::collection::vec(rect(), 0..6),
            reach in 0i32..40,
        ) {
            let mut lines = Lines::default();
            for o in &others {
                lines.add(*o);
            }
            let still = Edges { left: false, top: false, right: false, bottom: false };
            proptest::prop_assert_eq!(pull(r, still, &lines, reach), (0, 0));

            let (dx, dy) = pull(r, Edges::ALL, &lines, reach);
            proptest::prop_assert!(dx.abs() <= reach && dy.abs() <= reach);
            if dx != 0 {
                let on = |x: i32| lines.upright.iter().any(|l| l.at == x);
                proptest::prop_assert!(on(r.left + dx) || on(r.right + dx));
            }
            if dy != 0 {
                let on = |y: i32| lines.level.iter().any(|l| l.at == y);
                proptest::prop_assert!(on(r.top + dy) || on(r.bottom + dy));
            }
            // One axis at a time: moving along one never changes which
            // lines the window is beside by more than the reach allows,
            // so each is checked alone.
            let across = Rect { left: r.left + dx, right: r.right + dx, ..r };
            proptest::prop_assert_eq!(pull(across, Edges::ALL, &lines, reach).0, 0);
            let down = Rect { top: r.top + dy, bottom: r.bottom + dy, ..r };
            proptest::prop_assert_eq!(pull(down, Edges::ALL, &lines, reach).1, 0);
        }
    }
}
