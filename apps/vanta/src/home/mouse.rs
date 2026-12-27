//! The mouse where VANTA listens to it outside its own windows: a double
//! click on an empty spot of the desktop hides its icons, and another
//! brings them back (`04` S7: 0.1.0's "Double-click hides the icons",
//! [`vanta_core::settings::Settings::tweak_desktop_double`]), and the
//! Tweaks page's handy extras ([`super::extras`], `07` P2, 0.1.0's): the
//! wheel over Windows' taskbar for the volume, a middle click there that
//! closes the app, Alt + drag to move a window from anywhere in it, and
//! Ctrl + Shift + wheel to make a window more or less see-through. The
//! icons go the way the desktop's own menu hides them
//! ([`crate::desktop_click`]), so they stay as left when VANTA quits.
//!
//! One low-level mouse hook serves them all, on a thread of its own, in
//! place only while one of them is on and no game is in front (`08` §5):
//! a hook on the window in front (`EVENT_SYSTEM_FOREGROUND`) says when that
//! changes, so nothing is polled (`01` §5). A game is what 0.1.0 counted
//! as one ([`crate::hub::is_game`]): a program that fills its screen and
//! is not one of the known others. Windows waits for the hook at each move
//! of the mouse, so what takes a moment (the volume, another program's
//! window) is done on another thread.
//!
//! `#![allow(unsafe_code)]`: the hooks are Windows calls.

#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

use vanta_core::settings::Settings;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetDoubleClickTime, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetAncestor, GetMessageW, GetWindowRect,
    GetWindowThreadProcessId, IsZoomed, PostThreadMessageW, SetWindowPos, SetWindowsHookExW,
    UnhookWindowsHookEx, WindowFromPoint, EVENT_SYSTEM_FOREGROUND, GA_ROOT, HHOOK, MSG,
    MSLLHOOKSTRUCT, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, WH_MOUSE_LL,
    WINEVENT_OUTOFCONTEXT, WM_APP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL,
};

use vanta_shell::tracker;

use crate::lock_ext::LockSafe;
use crate::tweaks::{over, Over};

/// What the mouse is listened to for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wants {
    /// A double click on the desktop hides or shows its icons.
    pub desktop_double: bool,
    /// The wheel over Windows' taskbar moves the volume.
    pub volume_wheel: bool,
    /// A middle click on Windows' taskbar closes the app there.
    pub middle_close: bool,
    /// Alt + drag moves a window.
    pub alt_drag: bool,
    /// Ctrl + Shift + wheel over a window makes it see-through.
    pub wheel_opacity: bool,
}

impl Wants {
    /// What the settings ask for; with the VANTA `bar` in its place
    /// nothing is listened to for Windows' taskbar (the bar hears its own
    /// wheel and clicks, [`super::bar_apps`]).
    #[must_use]
    pub fn of(s: &Settings, bar: bool) -> Self {
        Self {
            desktop_double: s.tweak_desktop_double,
            volume_wheel: s.tweak_volume_wheel && !bar,
            middle_close: s.tweak_middle_close && !bar,
            alt_drag: s.tweak_alt_drag,
            wheel_opacity: s.tweak_wheel_opacity,
        }
    }

    fn any(self) -> bool {
        self != Self::default()
    }
}

const NONE: Wants = Wants {
    desktop_double: false,
    volume_wheel: false,
    middle_close: false,
    alt_drag: false,
    wheel_opacity: false,
};

/// What is chosen.
static WANTS: Mutex<Wants> = Mutex::new(NONE);
/// The thread that holds the hooks (0: not started).
static THREAD: AtomicU32 = AtomicU32::new(0);
/// The mouse hook is in place (tests).
static HELD: AtomicBool = AtomicBool::new(false);
/// The last press on the desktop: its time and place.
static PRESS: Mutex<(u32, POINT)> = Mutex::new((0, POINT { x: 0, y: 0 }));
/// The middle button went down on the taskbar and was kept from Windows:
/// so is its release.
static MIDDLE: AtomicBool = AtomicBool::new(false);
/// The window moved with Alt + drag (0: none), and where the pointer and
/// the window were when it began.
static DRAGGED: AtomicIsize = AtomicIsize::new(0);
static FROM: Mutex<(POINT, POINT)> = Mutex::new((POINT { x: 0, y: 0 }, POINT { x: 0, y: 0 }));

/// The thread looks again at what it should hold.
const AGAIN: u32 = WM_APP + 1;

/// Listens for what `wants` says from now on (the settings say; read at
/// start and after each change).
pub fn follow(wants: Wants) {
    let was = std::mem::replace(&mut *WANTS.lock_safe(), wants);
    if was.wheel_opacity && !wants.wheel_opacity {
        // The windows it made see-through are solid again.
        later(Work::Solid);
    }
    let thread = THREAD.load(Ordering::Relaxed);
    if thread == 0 {
        if !wants.any() {
            return;
        }
        static STARTED: AtomicBool = AtomicBool::new(false);
        if STARTED.swap(true, Ordering::AcqRel) {
            // Starting: it reads the choices once it runs.
            return;
        }
        let started = std::thread::Builder::new().name("mouse".into()).spawn(run);
        if let Err(e) = started {
            STARTED.store(false, Ordering::Release);
            crate::log::error("mouse", &e);
        }
        return;
    }
    // SAFETY: an empty message to a thread of this process.
    unsafe {
        let _ = PostThreadMessageW(thread, AGAIN, WPARAM(0), LPARAM(0));
    }
}

/// Whether the mouse hook is in place now (tests).
pub fn held() -> bool {
    HELD.load(Ordering::Relaxed)
}

/// What the thread holds now.
struct Hooks {
    front: Option<HWINEVENTHOOK>,
    mouse: Option<HHOOK>,
}

thread_local! {
    static HOOKS: std::cell::RefCell<Hooks> = const {
        std::cell::RefCell::new(Hooks { front: None, mouse: None })
    };
}

fn run() {
    let mut msg = MSG::default();
    // SAFETY: this thread's own message loop: the hooks' calls and its
    // own messages arrive through it. The queue is made before the thread
    // says it is there, so that no message to it is lost.
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, PM_NOREMOVE};
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
        reconsider();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == AGAIN {
                reconsider();
            }
            DispatchMessageW(&msg);
        }
    }
}

/// Whether the mouse hook should be in place.
fn hook_wanted(any: bool, game_in_front: bool) -> bool {
    any && !game_in_front
}

/// Holds the hooks the choices and the window in front call for: the
/// foreground hook while one is on, the mouse hook while one is on and no
/// game is in front.
fn reconsider() {
    let wanted = WANTS.lock_safe().any();
    let mouse = hook_wanted(wanted, wanted && game_in_front());
    HOOKS.with(|h| {
        let mut h = h.borrow_mut();
        // SAFETY: hooks set and taken away on this thread; the callbacks
        // are plain functions that live as long as the program.
        unsafe {
            if wanted && h.front.is_none() {
                let hook = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    None,
                    Some(front_changed),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                );
                h.front = (!hook.is_invalid()).then_some(hook);
            } else if !wanted {
                if let Some(hook) = h.front.take() {
                    let _ = UnhookWinEvent(hook);
                }
            }
            if mouse && h.mouse.is_none() {
                h.mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(pointer), None, 0).ok();
            } else if !mouse {
                if let Some(hook) = h.mouse.take() {
                    let _ = UnhookWindowsHookEx(hook);
                }
                // A press half way to a double click, a drag or a middle
                // press is forgotten: nothing is left half done for when
                // the hook comes back.
                *PRESS.lock_safe() = (0, POINT::default());
                DRAGGED.store(0, Ordering::Relaxed);
                MIDDLE.store(false, Ordering::Relaxed);
            }
        }
        HELD.store(h.mouse.is_some(), Ordering::Relaxed);
    });
}

unsafe extern "system" fn front_changed(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    tracker::came_to_front(hwnd.0 as isize);
    reconsider();
}

/// Whether the program in front counts as a game (0.1.0's rule).
pub(super) fn game_in_front() -> bool {
    if super::bar_full::filled().is_none() {
        return false;
    }
    // SAFETY: plain queries; a window gone meanwhile makes them fail.
    let pid = unsafe {
        let front = HWND(tracker::front() as *mut _);
        let mut pid = 0u32;
        GetWindowThreadProcessId(front, Some(&mut pid));
        pid
    };
    crate::hub::is_game(&exe_of(pid), true, false)
}

/// A process's file name, in lower case (empty when it cannot be read).
fn exe_of(pid: u32) -> String {
    // SAFETY: a handle opened here, read once and closed; the buffer is of
    // the length passed.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        if read.is_err() {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().unwrap_or_default().to_lowercase()
    }
}

// ── What takes a moment ─────────────────────────────────────────────────

/// Work the mouse asked for, done on a thread of its own, in order.
enum Work {
    /// The speakers' volume moved by this part of it.
    Volume(f32),
    /// This window more (or less) see-through by so many notches.
    Opacity(isize, f32),
    /// Every window made see-through is solid again.
    Solid,
}

fn later(work: Work) {
    static WORK: Mutex<Option<Sender<Work>>> = Mutex::new(None);
    let mut slot = WORK.lock_safe();
    if slot.is_none() {
        let (tx, rx) = channel::<Work>();
        let started = std::thread::Builder::new()
            .name("mouse-work".into())
            .spawn(move || {
                for work in rx {
                    match work {
                        Work::Volume(step) => vanta_core::speakers::nudge_speakers(step),
                        Work::Opacity(window, notches) => {
                            crate::tweaks::change_opacity(HWND(window as *mut _), notches);
                        }
                        Work::Solid => crate::tweaks::restore_opacity(),
                    }
                }
            });
        if let Err(e) = started {
            crate::log::error("mouse", &e);
            return;
        }
        *slot = Some(tx);
    }
    if let Some(tx) = slot.as_ref() {
        let _ = tx.send(work);
    }
}

/// One turn of the wheel by `delta` (120 a notch) moves the volume, 2 %
/// a notch as Windows' own volume icon does. From any thread.
pub(super) fn turn_volume(delta: i32) {
    later(Work::Volume(delta as f32 / WHEEL_NOTCH * 0.02));
}

/// One notch of the wheel.
const WHEEL_NOTCH: f32 = 120.0;

// ── The hook ────────────────────────────────────────────────────────────

/// The top-level window at `pt`.
fn root_at(pt: POINT) -> HWND {
    // SAFETY: plain window queries.
    unsafe { GetAncestor(WindowFromPoint(pt), GA_ROOT) }
}

fn down(vk: VIRTUAL_KEY) -> bool {
    // SAFETY: a plain question about a key.
    unsafe { GetAsyncKeyState(i32::from(vk.0)) < 0 }
}

/// Whether a press at `at` (ms) and `pt` makes a double click with the
/// last one: within Windows' double-click time and 4 pixels.
fn doubles(last: (u32, POINT), at: u32, pt: POINT, within: u32) -> bool {
    let (was_at, was) = last;
    was_at != 0
        && (pt.x - was.x).abs() <= 4
        && (pt.y - was.y).abs() <= 4
        && at.wrapping_sub(was_at) <= within
}

/// What a turn of the wheel does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turn {
    Volume,
    Opacity,
}

/// What a turn of the wheel does, with Ctrl and Shift held (`keys`) or
/// not. `under` says what is under the pointer: asked only when a choice
/// can apply (the question goes to another program's window, and the wheel
/// must not wait on it).
fn turn(w: Wants, keys: bool, under: impl FnOnce() -> Over) -> Option<Turn> {
    let opacity = w.wheel_opacity && keys;
    if !w.volume_wheel && !opacity {
        return None;
    }
    match under() {
        Over::Taskbar if w.volume_wheel => Some(Turn::Volume),
        Over::App if opacity => Some(Turn::Opacity),
        _ => None,
    }
}

/// A press of a key nothing answers to: Alt let go after a drag would
/// otherwise open the window's menu, as Alt pressed alone does.
fn spoil_alt() {
    // Not given to any key by Windows.
    const NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
    let press = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: NOTHING,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let both = [press(KEYBD_EVENT_FLAGS(0)), press(KEYEVENTF_KEYUP)];
    // SAFETY: two filled inputs and their size.
    unsafe { SendInput(&both, std::mem::size_of::<INPUT>() as i32) };
}

/// Answers a mouse event: true when it is kept from the window under the
/// pointer.
fn answer(msg: u32, info: &MSLLHOOKSTRUCT) -> bool {
    if msg == WM_MOUSEMOVE {
        let window = DRAGGED.load(Ordering::Relaxed);
        if window != 0 {
            let (from, corner) = *FROM.lock_safe();
            // SAFETY: a window's place, asked of it without waiting (one
            // that is gone ignores it).
            unsafe {
                let _ = SetWindowPos(
                    HWND(window as *mut _),
                    None,
                    corner.x + info.pt.x - from.x,
                    corner.y + info.pt.y - from.y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
        return false;
    }
    let wants = *WANTS.lock_safe();
    match msg {
        WM_MOUSEWHEEL => {
            let keys = wants.wheel_opacity && down(VK_CONTROL) && down(VK_SHIFT);
            let mut root = HWND::default();
            let delta = i32::from((info.mouseData >> 16) as u16 as i16);
            let does = turn(wants, keys, || {
                root = root_at(info.pt);
                over(root)
            });
            match does {
                Some(Turn::Volume) => turn_volume(delta),
                Some(Turn::Opacity) => {
                    later(Work::Opacity(root.0 as isize, delta as f32 / WHEEL_NOTCH));
                }
                None => return false,
            }
            true
        }
        WM_LBUTTONDOWN if wants.alt_drag && down(VK_MENU) => {
            let root = root_at(info.pt);
            // SAFETY: a plain window query.
            let large = unsafe { IsZoomed(root) }.as_bool();
            if large || !matches!(over(root), Over::App | Over::Settings) {
                return false;
            }
            let mut rect = RECT::default();
            // SAFETY: a valid RECT to fill.
            if unsafe { GetWindowRect(root, &mut rect) }.is_err() {
                return false;
            }
            let corner = POINT {
                x: rect.left,
                y: rect.top,
            };
            *FROM.lock_safe() = (info.pt, corner);
            DRAGGED.store(root.0 as isize, Ordering::Relaxed);
            spoil_alt();
            true
        }
        WM_LBUTTONDOWN if wants.desktop_double => {
            if over(root_at(info.pt)) == Over::Desktop {
                let mut press = PRESS.lock_safe();
                // SAFETY: no arguments.
                let within = unsafe { GetDoubleClickTime() };
                if doubles(*press, info.time, info.pt, within) {
                    *press = (0, info.pt);
                    // Answered off the hook's thread; the click itself goes
                    // on to Windows (on an icon it opens it).
                    crate::desktop_click::double_click(info.pt.x, info.pt.y);
                } else {
                    *press = (info.time.max(1), info.pt);
                }
            }
            false
        }
        WM_LBUTTONUP => DRAGGED.swap(0, Ordering::Relaxed) != 0,
        // The click it plays back itself goes on to Windows.
        WM_MBUTTONDOWN | WM_MBUTTONUP if info.dwExtraInfo == crate::taskbar_extras::OURS => false,
        WM_MBUTTONDOWN if wants.middle_close => {
            let root = root_at(info.pt);
            if over(root) != Over::Taskbar {
                return false;
            }
            MIDDLE.store(true, Ordering::Relaxed);
            // Answered off the hook's thread: which button it is takes a
            // moment to find out.
            crate::taskbar_extras::middle_click(root.0 as isize, info.pt.x, info.pt.y);
            true
        }
        WM_MBUTTONUP => MIDDLE.swap(false, Ordering::Relaxed),
        _ => false,
    }
}

unsafe extern "system" fn pointer(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for WH_MOUSE_LL, `l` points at this structure.
        let info = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
        if answer(w.0 as u32, info) {
            return LRESULT(1);
        }
    }
    // SAFETY: passes the event on unchanged.
    unsafe { CallNextHookEx(None, code, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_presses_near_and_soon_make_a_double_click() {
        let p = |x, y| POINT { x, y };
        assert!(doubles((1000, p(10, 10)), 1300, p(12, 13), 500));
        assert!(
            !doubles((1000, p(10, 10)), 1600, p(10, 10), 500),
            "too late"
        );
        assert!(!doubles((1000, p(10, 10)), 1100, p(20, 10), 500), "too far");
        assert!(
            !doubles((0, p(10, 10)), 100, p(10, 10), 500),
            "no press before"
        );
        // The clock's wrap.
        assert!(doubles((u32::MAX - 100, p(0, 0)), 100, p(0, 0), 500));
    }

    #[test]
    fn the_hook_is_never_there_while_a_game_is_in_front() {
        assert!(hook_wanted(true, false));
        assert!(!hook_wanted(true, true));
        assert!(!hook_wanted(false, false));
        assert!(!hook_wanted(false, true));
    }

    #[test]
    fn the_vanta_bar_takes_the_taskbars_choices_off_the_hook() {
        let mut s = Settings::default();
        s.tweak_volume_wheel = true;
        s.tweak_middle_close = true;
        let w = Wants::of(&s, false);
        assert!(w.volume_wheel && w.middle_close);
        // Nothing else on: no hook at all with the bar.
        assert!(!Wants::of(&s, true).any());
        s.tweak_alt_drag = true;
        s.tweak_wheel_opacity = true;
        s.tweak_desktop_double = true;
        let w = Wants::of(&s, true);
        assert!(w.alt_drag && w.wheel_opacity && w.desktop_double);
    }

    #[test]
    fn a_turn_of_the_wheel_asks_whats_under_it_only_when_a_choice_applies() {
        let never = || -> Over { panic!("asked") };
        assert_eq!(turn(NONE, true, never), None);
        let see_through = Wants {
            wheel_opacity: true,
            ..NONE
        };
        assert_eq!(turn(see_through, false, never), None);
        assert_eq!(turn(see_through, true, || Over::App), Some(Turn::Opacity));
        // Not the taskbar, the desktop or VANTA's own windows.
        for o in [Over::Taskbar, Over::Desktop, Over::Settings, Over::Vanta] {
            assert_eq!(turn(see_through, true, || o), None, "{o:?}");
        }
        let volume = Wants {
            volume_wheel: true,
            ..NONE
        };
        assert_eq!(turn(volume, false, || Over::Taskbar), Some(Turn::Volume));
        assert_eq!(turn(volume, true, || Over::App), None);
        // Both on, the keys held: each where it applies.
        let both = Wants {
            wheel_opacity: true,
            ..volume
        };
        assert_eq!(turn(both, true, || Over::Taskbar), Some(Turn::Volume));
        assert_eq!(turn(both, true, || Over::App), Some(Turn::Opacity));
        assert_eq!(turn(both, false, || Over::App), None);
    }
}
