//! Windows' own panels, opened from the bar's system area as from its
//! taskbar (`04` S1.6): Start, Search, Task View, Widgets, the quick
//! settings, the notification center and the desktop, by the keys and the
//! message Muelle 0.1.34 uses (`crates/muelle-shell/src/launcher.rs`, MIT).
//! Windows places these at the edge of the work area, so at the bar.
//!
//! The hidden icons' flyout opens above the button of Windows' hidden
//! taskbar that was pressed for it ([`crate::tray`]), not above the bar's
//! own, and at the height of that taskbar, which may be lower than the bar's
//! top: [`hold`] moves it over the bar's button, its foot on the bar's top,
//! as Muelle keeps its hidden-icons flyout under its own arrow
//! (`keep_under`), and keeps it there while it stays open. The input indicator's opens in the display's
//! corner, as from the taskbar, but on the hidden taskbar's edge, which may
//! be down out of sight: [`hold`] keeps it on the bar's. Under a bar at the
//! screen's top (`04` S1.7) both hang from the bar's foot instead, as
//! Muelle's hidden-icons flyout hangs from its menu bar. When a flyout
//! closes, the hidden taskbar may be left with the foreground; the bar then
//! gives it back ([`leave_hidden_taskbar`], Muelle's).
#![allow(unsafe_code)]

use std::cell::Cell;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_A, VK_D, VK_LWIN, VK_N, VK_S, VK_TAB, VK_W,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetForegroundWindow, GetShellWindow, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, PostMessageW, SetForegroundWindow, SetWindowPos,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, OBJID_WINDOW,
    SC_TASKLIST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    WINEVENT_OUTOFCONTEXT, WM_SYSCOMMAND,
};

/// One of Windows' panels the bar opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Start,
    Search,
    TaskView,
    Widgets,
    /// The network, volume and battery's panel.
    QuickSettings,
    /// The notification center and calendar.
    Notifications,
    /// Every window minimised, or back.
    Desktop,
}

/// Opens `panel`, or closes it if it is open, as the taskbar's button
/// does. `bar` is the window clicked, which may take the foreground for the
/// keys when an app running as administrator has it.
pub fn open(panel: Panel, bar: isize) {
    match panel {
        Panel::Start => open_start_menu(bar),
        Panel::Search => tap(&[VK_LWIN, VK_S], bar),
        Panel::TaskView => tap(&[VK_LWIN, VK_TAB], bar),
        Panel::Widgets => tap(&[VK_LWIN, VK_W], bar),
        Panel::QuickSettings => tap(&[VK_LWIN, VK_A], bar),
        Panel::Notifications => tap(&[VK_LWIN, VK_N], bar),
        Panel::Desktop => tap(&[VK_LWIN, VK_D], bar),
    }
}

/// Asks the taskbar for Start directly: a simulated Windows key did
/// nothing after a click with no window open, only the desktop (Muelle's
/// issue #118). The key remains for when the taskbar is missing.
fn open_start_menu(bar: isize) {
    // SAFETY: A lookup and a queued system command to Explorer's taskbar,
    // which opens Start for it; nothing is read back.
    let asked = unsafe {
        FindWindowW(w!("Shell_TrayWnd"), None).is_ok_and(|taskbar| {
            PostMessageW(
                Some(taskbar),
                WM_SYSCOMMAND,
                WPARAM(SC_TASKLIST as usize),
                LPARAM(0),
            )
            .is_ok()
        })
    };
    if !asked {
        tap(&[VK_LWIN], bar);
    }
}

/// Presses the given keys together and releases them.
///
/// Windows drops simulated input aimed at a program running as
/// administrator (UIPI), so with one in front the Windows key did nothing.
/// The bar then first takes the focus itself, which it may because the user
/// just clicked it, and the keys go to an ordinary process.
fn tap(keys: &[VIRTUAL_KEY], bar: isize) {
    if foreground_is_elevated() && bar != 0 {
        // SAFETY: Focuses the bar's own window.
        unsafe {
            let _ = SetForegroundWindow(HWND(bar as *mut _));
        }
    }
    let key = |vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs: Vec<INPUT> = keys
        .iter()
        .map(|&vk| key(vk, KEYBD_EVENT_FLAGS(0)))
        .chain(keys.iter().rev().map(|&vk| key(vk, KEYEVENTF_KEYUP)))
        .collect();
    // SAFETY: The array lives for the duration of the call.
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

fn foreground_is_elevated() -> bool {
    // SAFETY: Read-only queries on the foreground window.
    let pid = unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));
        pid
    };
    process_is_elevated(pid)
}

/// Whether process `pid` runs as administrator; true when that cannot be
/// read, as for such a process.
fn process_is_elevated(pid: u32) -> bool {
    // SAFETY: Read-only queries; both handles are closed before returning.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return true;
        };
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token).is_ok();
        let _ = CloseHandle(process);
        if !opened {
            return true;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0u32;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(token);
        !read || elevation.TokenIsElevated != 0
    }
}

/// How long after a press the flyout it opens may take to show.
const HOLD_OPEN: Duration = Duration::from_millis(1500);
/// How long the hook stays after the flyout closed, to hide the tooltip
/// the hidden taskbar's button shows when it gets the focus back.
const HOLD_AFTER: Duration = Duration::from_millis(1500);
/// Space kept between the flyout and the sides of the display, in pixels.
const MARGIN: i32 = 6;

/// Where [`hold`] keeps a flyout of the hidden taskbar, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// The hidden icons' flyout: kept centred on `to` (the centre of the
    /// bar's own button) and clear of the bar, whichever side of it the
    /// screen's middle is.
    Over { to: i32, bar: Side },
    /// The input indicator's flyout: kept with its bottom on `top`, the
    /// bar's top edge, where Windows puts it on its taskbar's.
    Above { top: i32 },
    /// The input indicator's flyout under a bar at the screen's top: kept
    /// with its top on `bottom`, the bar's foot.
    Below { bottom: i32 },
}

/// The side of the bar a flyout opens to, and the bar's edge there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Over a bar at the screen's foot: the bar's top.
    Above(i32),
    /// Under a bar at the screen's top: the bar's foot.
    Below(i32),
}

/// The flyout being kept at the bar.
#[derive(Clone, Copy, Default)]
struct Held {
    hook: isize,
    keep: Option<Keep>,
    /// The flyout once it showed.
    flyout: isize,
    /// Until when a flyout may show, then until when the hook stays.
    until: Option<Instant>,
    /// Told when the flyout opens (`wParam` 1) and when it closes (0).
    window: isize,
    message: u32,
}

thread_local! {
    static HELD: Cell<Held> = Cell::new(Held::default());
}

/// Keeps the next flyout of the hidden taskbar that Explorer shows where
/// `keep` says, while it is open. Posts `message` to `window` when it opens
/// (`wParam` 1) and when it closes (0). On the UI thread: Windows' events come through its message loop.
pub fn hold(keep: Keep, window: isize, message: u32) {
    release();
    // SAFETY: A read-only lookup of the taskbar's process.
    let explorer = unsafe {
        FindWindowW(w!("Shell_TrayWnd"), None).map_or(0, |taskbar| {
            let mut pid = 0;
            GetWindowThreadProcessId(taskbar, Some(&mut pid));
            pid
        })
    };
    if explorer == 0 {
        return;
    }
    // SAFETY: Out of context, Explorer's windows only: delivered through
    // this thread's message loop; undone in `release`. From a window's end
    // (the input indicator's flyout closes so) to its moves.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_DESTROY,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(on_event),
            explorer,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if hook.is_invalid() {
        return;
    }
    HELD.with(|h| {
        h.set(Held {
            hook: hook.0 as isize,
            keep: Some(keep),
            flyout: 0,
            until: Some(Instant::now() + HOLD_OPEN),
            window,
            message,
        });
    });
}

/// Whether a flyout [`hold`] moved is open.
#[must_use]
pub fn holding() -> bool {
    let flyout = HELD.with(|h| h.get().flyout);
    // SAFETY: Read-only check of a window that may be gone.
    flyout != 0 && unsafe { IsWindowVisible(HWND(flyout as *mut _)) }.as_bool()
}

/// Whether the hidden icons' flyout is open at the bar.
#[must_use]
pub fn hidden_icons_open() -> bool {
    matches!(HELD.with(Cell::get).keep, Some(Keep::Over { .. })) && holding()
}

/// Tells the bar's window that the flyout opened or closed.
fn tell(held: Held, open: bool) {
    if held.window != 0 {
        // SAFETY: Posting only, to the bar's window.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(held.window as *mut _)),
                held.message,
                WPARAM(usize::from(open)),
                LPARAM(0),
            );
        }
    }
}

/// Stops following the flyout.
pub fn release() {
    let held = HELD.with(|h| h.replace(Held::default()));
    if held.hook != 0 {
        // SAFETY: Our own hook, undone once.
        unsafe {
            let _ = UnhookWinEvent(HWINEVENTHOOK(held.hook as *mut _));
        }
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    if object != OBJID_WINDOW.0 || child != 0 {
        return;
    }
    let mut held = HELD.with(Cell::get);
    let now = Instant::now();
    if held.until.is_some_and(|until| now > until) {
        release();
        return;
    }
    let Some(keep) = held.keep else {
        return;
    };
    let raw = hwnd.0 as isize;
    let gone = event == EVENT_OBJECT_HIDE || event == EVENT_OBJECT_DESTROY;
    if held.flyout == 0 {
        if gone {
            return;
        }
        let Some(rect) = window_rect(hwnd) else {
            return;
        };
        if !is_held_flyout(hwnd, keep) {
            // Another of Explorer's popups: not the pressed button's.
            crate::taskbar::hide_ghost_popup(hwnd);
            return;
        }
        held.flyout = raw;
        held.until = None;
        HELD.with(|h| h.set(held));
        place(hwnd, rect, keep);
        tell(held, true);
        return;
    }
    if raw != held.flyout {
        if !gone {
            crate::taskbar::hide_ghost_popup(hwnd);
        }
        return;
    }
    if gone {
        if held.until.is_none() {
            held.until = Some(now + HOLD_AFTER);
            HELD.with(|h| h.set(held));
            tell(held, false);
        }
        return;
    }
    if held.until.is_none() {
        if let Some(rect) = window_rect(hwnd) {
            place(hwnd, rect, keep);
        }
    }
}

/// The window of the input indicator's flyout, which lists the keyboards.
const INPUT_FLYOUT: &str = "Shell_InputSwitchTopLevelWindow";

/// Whether `hwnd`, which Explorer just showed or moved, is the flyout `keep`
/// is for. One that is there but out of sight is not: the taskbar's row of
/// apps has a window of the same kind for those that do not fit.
fn is_held_flyout(hwnd: HWND, keep: Keep) -> bool {
    match keep {
        Keep::Over { .. } => {
            // SAFETY: Read-only check of a window that may be gone.
            is_overflow(hwnd)
                && unsafe { IsWindowVisible(hwnd) }.as_bool()
                && !crate::tracker::is_cloaked(hwnd)
        }
        Keep::Above { .. } | Keep::Below { .. } => crate::tracker::class_name(hwnd) == INPUT_FLYOUT,
    }
}

/// Whether `hwnd` is the hidden icons' flyout, by its class (Muelle's
/// `is_overflow`).
fn is_overflow(hwnd: HWND) -> bool {
    matches!(
        crate::tracker::class_name(hwnd).as_str(),
        "TopLevelWindowForOverflowXamlIsland" | "NotifyIconOverflowWindow"
    )
}

/// Moves `flyout`, now at `rect`, where `keep` says.
fn place(flyout: HWND, rect: RECT, keep: Keep) {
    match keep {
        Keep::Over { to, bar } => keep_over(flyout, rect, to, bar),
        Keep::Above { top } => keep_above(flyout, rect, top),
        Keep::Below { bottom } => keep_below(flyout, rect, bottom),
    }
}

/// Moves `flyout` (keeping its size and left) so its top is on `bottom`.
fn keep_below(flyout: HWND, rect: RECT, bottom: i32) {
    let Some(screen) = crate::taskbar::screen_at(POINT {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    }) else {
        return;
    };
    let Some(y) = below(screen, rect, bottom) else {
        return;
    };
    // SAFETY: Moves a window of the same user session; its size and
    // z-order stay as Windows set them.
    unsafe {
        let _ = SetWindowPos(
            flyout,
            None,
            rect.left,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// The top that puts a window at `rect` with its top on `bottom`. None
/// once it is there, and while it covers its whole display (`screen`).
fn below(screen: RECT, rect: RECT, bottom: i32) -> Option<i32> {
    let height = rect.bottom - rect.top;
    (height < screen.bottom - screen.top && rect.top != bottom).then_some(bottom)
}

/// Moves `flyout` (keeping its size and left) so its bottom is on `top`.
fn keep_above(flyout: HWND, rect: RECT, top: i32) {
    let Some(screen) = crate::taskbar::screen_at(POINT {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    }) else {
        return;
    };
    let Some(y) = above(screen, rect, top) else {
        return;
    };
    // SAFETY: Moves a window of the same user session; its size and
    // z-order stay as Windows set them.
    unsafe {
        let _ = SetWindowPos(
            flyout,
            None,
            rect.left,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// The top that puts a window at `rect` with its bottom on `top`. None
/// once it is there, and while it covers its whole display (`screen`), as
/// it does before Windows lays it out.
fn above(screen: RECT, rect: RECT, top: i32) -> Option<i32> {
    let height = rect.bottom - rect.top;
    (height < screen.bottom - screen.top && rect.bottom != top).then_some(top - height)
}

fn window_rect(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid out parameter; a gone window fails the call.
    unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    (rect.right > rect.left && rect.bottom > rect.top).then_some(rect)
}

/// Moves `flyout` (keeping its size) so it is centred on `to`, inside its
/// display and clear of the bar.
fn keep_over(flyout: HWND, rect: RECT, to: i32, bar: Side) {
    let (Side::Above(edge) | Side::Below(edge)) = bar;
    let Some(screen) = crate::taskbar::screen_at(POINT { x: to, y: edge }) else {
        return;
    };
    let Some((left, top)) = over(screen, rect, to, bar, shadow_space(flyout)) else {
        return;
    };
    // SAFETY: Moves a window of the same user session; its size and
    // z-order stay as Windows set them.
    unsafe {
        let _ = SetWindowPos(
            flyout,
            None,
            left,
            top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// Where a flyout at `rect` goes to be centred on `to` and clear of the bar:
/// its foot on the bar's top, so that `space`, what Windows 11 leaves clear
/// round it for its shadow, parts the two as over its own taskbar; or
/// hanging from the bar's foot, that space over the bar (Muelle's
/// `keep_under`). None once it is there, and while it covers its whole
/// display (`screen`), as it does before Windows lays it out.
fn over(screen: RECT, rect: RECT, to: i32, bar: Side, space: i32) -> Option<(i32, i32)> {
    let height = rect.bottom - rect.top;
    let left = centred(screen, rect.right - rect.left, to);
    let top = match bar {
        Side::Above(top) => (top - height).max(screen.top),
        Side::Below(foot) => foot - space,
    };
    (height < screen.bottom - screen.top && (left, top) != (rect.left, rect.top))
        .then_some((left, top))
}

/// The clear space Windows 11 leaves round its hidden icons' flyout inside
/// its window, for its shadow (Muelle's `HIDDEN_ICONS_INSET`: 12 pixels at
/// 96 DPI, measured on 25H2); Windows 10's has none.
fn shadow_space(flyout: HWND) -> i32 {
    if crate::tracker::class_name(flyout) != "TopLevelWindowForOverflowXamlIsland" {
        return 0;
    }
    // SAFETY: Read-only; 0 for a window that is gone, then no space.
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(flyout) };
    SHADOW_SPACE * dpi as i32 / 96
}

/// See [`shadow_space`].
const SHADOW_SPACE: i32 = 12;

/// The left of a window `width` wide centred on `center`, inside `screen`
/// with [`MARGIN`] to spare.
fn centred(screen: RECT, width: i32, center: i32) -> i32 {
    let left = center - width / 2;
    let lowest = screen.left + MARGIN;
    let highest = (screen.right - MARGIN - width).max(lowest);
    left.clamp(lowest, highest)
}

/// Gives the focus to the first of `windows` (front to back) that is on
/// screen, or to the desktop when none is, as a click on it would: after a
/// flyout of the hidden taskbar closed, the taskbar keeps the foreground,
/// and its focused button then shows its tooltip over the desktop
/// (Muelle's `focus_front_or_desktop`). Nothing while a flyout is held.
/// Whether the taskbar had it: a tooltip may come a moment later still.
pub fn leave_hidden_taskbar(windows: &[isize]) -> bool {
    // SAFETY: Read-only checks and one focus request; they have no effect
    // on a window that is gone, or when Windows refuses the request.
    unsafe {
        if holding() || !crate::taskbar::is_hidden(GetForegroundWindow()) {
            return false;
        }
        crate::taskbar::dismiss_hidden_tooltips();
    }
    focus_front(windows);
    true
}

/// Closes the flyout kept at the bar as a click on another window does: the
/// focus goes to the first of `windows` on screen, or to the desktop.
pub fn leave_flyout(windows: &[isize]) {
    if holding() {
        focus_front(windows);
    }
}

/// Gives the focus to the first of `windows` (front to back) that is on
/// screen, or to the desktop when none is.
fn focus_front(windows: &[isize]) {
    // SAFETY: Read-only checks and one focus request; they have no effect
    // on a window that is gone, or when Windows refuses the request.
    unsafe {
        let front = windows
            .iter()
            .map(|&raw| HWND(raw as *mut _))
            .find(|&hwnd| {
                IsWindowVisible(hwnd).as_bool()
                    && !IsIconic(hwnd).as_bool()
                    && !crate::tracker::is_cloaked(hwnd)
            })
            .unwrap_or_else(|| GetShellWindow());
        if !front.is_invalid() {
            let _ = SetForegroundWindow(front);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flyout_is_centred_over_the_button_inside_its_display() {
        let screen = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(centred(screen, 293, 400), 400 - 146);
        // Near the left edge: kept clear of it.
        assert_eq!(centred(screen, 405, 60), MARGIN);
        // Near the right edge.
        assert_eq!(centred(screen, 405, 1900), 1920 - MARGIN - 405);
        // A second display to the left.
        let left = RECT {
            left: -1280,
            top: 0,
            right: 0,
            bottom: 1024,
        };
        assert_eq!(centred(left, 200, -640), -740);
    }

    /// On a screen 2560 by 1440 the hidden taskbar had the box 44 pixels
    /// lower than the bar's top: over the clock, the volume and the arrow.
    #[test]
    fn the_hidden_icons_open_over_the_bar_and_never_on_it() {
        let screen = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let low = RECT {
            left: 60,
            top: 1240,
            right: 252,
            bottom: 1436,
        };
        let bar = Side::Above(1392);
        let (left, top) = over(screen, low, 230, bar, 12).expect("it is moved");
        assert_eq!((left, top), (134, 1392 - 196));
        let placed = RECT {
            left,
            top,
            right: left + 192,
            bottom: 1392,
        };
        assert_eq!(over(screen, placed, 230, bar, 12), None);
        // Before Windows lays it out it covers the whole display.
        assert_eq!(over(screen, screen, 230, bar, 12), None);
        // Under a bar at the top it hangs from the bar's foot.
        assert_eq!(over(screen, low, 230, Side::Below(48), 12), Some((134, 36)));
    }

    /// The input indicator's flyout on this laptop's screen (125%):
    /// Windows put it on its hidden taskbar's edge, down out of sight at
    /// 1078; the bar's top is 1020.
    #[test]
    fn the_input_flyout_sits_on_the_bar() {
        let screen = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let low = RECT {
            left: 0,
            top: 785,
            right: 480,
            bottom: 1078,
        };
        assert_eq!(above(screen, low, 1020), Some(727));
        // Where Windows puts it when its taskbar is up: left as it is.
        let placed = RECT {
            top: 727,
            bottom: 1020,
            ..low
        };
        assert_eq!(above(screen, placed, 1020), None);
        // Shown over the whole display before it is laid out.
        assert_eq!(above(screen, screen, 1020), None);
    }

    #[test]
    fn a_flyout_under_a_top_bar_hangs_from_its_foot() {
        let screen = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let low = RECT {
            left: 1500,
            top: 700,
            right: 1800,
            bottom: 1000,
        };
        assert_eq!(below(screen, low, 60), Some(60));
        let placed = RECT {
            top: 60,
            bottom: 360,
            ..low
        };
        assert_eq!(below(screen, placed, 60), None);
        assert_eq!(below(screen, screen, 60), None);
    }

    #[test]
    fn an_unreadable_process_counts_as_elevated() {
        assert!(process_is_elevated(0));
    }
}
