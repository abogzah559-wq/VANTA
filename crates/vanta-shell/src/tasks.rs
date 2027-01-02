//! The open apps and their windows as the VANTA bar shows them (`04` S1.2):
//! grouped by app, in the order they first appeared, each window with what
//! its taskbar button would show (minimised, on another virtual desktop,
//! flashing, a progress bar, an overlay icon).
//!
//! Kept up to date by Windows' events alone. The shell tells a hidden
//! window of ours when a window opens, closes, is activated, retitled or
//! flashes ([`RegisterShellHookWindow`]); window events say when one is
//! minimised, restored, cloaked (another virtual desktop) or uncloaked, and
//! which is in front. A burst of events is read once, 40 ms after the
//! first (Muelle's dock's delay): the windows are listed again with
//! [`WindowTracker`]. No timer runs while nothing changes.
//!
//! While Windows' taskbar is hidden, the calls apps make to their taskbar
//! button (progress bars, overlay icons) come here ([`taskband`]).
//!
//! VANTA's own, built on Muelle's tracker and taskband (`tracker.rs`,
//! `taskband.rs`) as its dock uses them (`apps/dock/src/app/events.rs`,
//! `lifecycle.rs`, `overlays.rs`).

// `allow(unsafe_code)`: the shell hook, window events and the hidden
// windows are Win32 calls with no safe wrapper.
#![allow(unsafe_code)]

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use windows::{
    core::{w, Error, Result, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Dwm::DWM_CLOAKED_SHELL,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            WindowsAndMessaging::{
                CopyIcon, CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyIcon,
                DestroyWindow, GetForegroundWindow, IsIconic, KillTimer, PostMessageW,
                RegisterClassW, RegisterShellHookWindow, RegisterWindowMessageW, SetTimer,
                EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_CAPTURESTART,
                EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART,
                EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, HICON, OBJID_WINDOW,
                WINDOW_EX_STYLE, WINEVENT_OUTOFCONTEXT, WM_APP, WM_TIMER, WNDCLASSW,
                WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    },
};

use crate::{
    attention::Attention,
    taskband::{self, Progress},
    tracker::{self, TrackedWindow, WindowTracker},
};

/// An overlay icon as its app last set it: our own copy, destroyed with
/// the last clone. Two are equal when they are the same copy.
#[derive(Clone, Debug)]
pub struct Overlay(Rc<Icon>);

#[derive(Debug)]
struct Icon(HICON);

impl Drop for Icon {
    fn drop(&mut self) {
        // SAFETY: Our own copy, destroyed once.
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

impl Overlay {
    /// The icon, alive as long as this overlay.
    #[must_use]
    pub fn icon(&self) -> HICON {
        self.0 .0
    }
}

impl PartialEq for Overlay {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// One window, as its taskbar button shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub hwnd: isize,
    pub minimized: bool,
    /// On another virtual desktop (the shell cloaks it there). Windows'
    /// taskbar shows only the desktop in front's windows by default.
    pub elsewhere: bool,
    /// Asked for attention (flashed) and not activated since.
    pub flashing: bool,
    pub progress: Option<Progress>,
    pub overlay: Option<Overlay>,
}

/// An app and its windows, in the order they first appeared.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    /// As [`tracker::normalize_id`] writes it: the program's path in lower
    /// case, or `shell:AppsFolder\<AppUserModelID>`.
    pub id: String,
    pub windows: Vec<Window>,
}

/// The open apps, in the order they first appeared.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub apps: Vec<App>,
    /// The window in front (the one with the keyboard), as Windows last
    /// said: its app's button shows it (`04` S1.3).
    pub front: isize,
}

impl Model {
    /// Every window, app by app.
    pub fn windows(&self) -> impl Iterator<Item = &Window> {
        self.apps.iter().flat_map(|app| app.windows.iter())
    }

    /// The app `hwnd` belongs to.
    #[must_use]
    pub fn app_of(&self, hwnd: isize) -> Option<&App> {
        self.apps
            .iter()
            .find(|app| app.windows.iter().any(|window| window.hwnd == hwnd))
    }
}

/// A window as listed, with whether it is on another virtual desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Listed {
    window: TrackedWindow,
    elsewhere: bool,
}

/// What is kept for a window besides what listing it tells.
#[derive(Default)]
struct Marks {
    attention: Attention,
    progress: HashMap<isize, Progress>,
    overlays: HashMap<isize, Overlay>,
}

/// The model for `listed`: apps and windows already in `previous` keep
/// their places, new ones follow in the order listed (as Muelle's roster
/// adds open apps).
fn arrange(previous: &Model, listed: &[Listed], marks: &Marks) -> Model {
    let mut ids: Vec<&str> = previous
        .apps
        .iter()
        .map(|app| app.id.as_str())
        .filter(|id| listed.iter().any(|l| l.window.app_id == *id))
        .collect();
    for l in listed {
        if !ids.contains(&l.window.app_id.as_str()) {
            ids.push(&l.window.app_id);
        }
    }
    let apps = ids
        .into_iter()
        .map(|id| {
            let mine: Vec<&Listed> = listed.iter().filter(|l| l.window.app_id == id).collect();
            let before = previous.apps.iter().find(|app| app.id == id);
            let mut order: Vec<isize> = before
                .map(|app| {
                    app.windows
                        .iter()
                        .map(|window| window.hwnd)
                        .filter(|hwnd| mine.iter().any(|l| l.window.hwnd == *hwnd))
                        .collect()
                })
                .unwrap_or_default();
            for l in &mine {
                if !order.contains(&l.window.hwnd) {
                    order.push(l.window.hwnd);
                }
            }
            let windows = order
                .into_iter()
                .filter_map(|hwnd| mine.iter().find(|l| l.window.hwnd == hwnd))
                .map(|l| Window {
                    hwnd: l.window.hwnd,
                    minimized: l.window.minimized,
                    elsewhere: l.elsewhere,
                    flashing: marks.attention.contains(l.window.hwnd),
                    progress: marks.progress.get(&l.window.hwnd).copied(),
                    overlay: marks.overlays.get(&l.window.hwnd).cloned(),
                })
                .collect();
            App {
                id: id.to_owned(),
                windows,
            }
        })
        .collect();
    Model {
        apps,
        front: previous.front,
    }
}

/// How long a burst of events is gathered before the windows are read.
const SYNC_DELAY_MS: u32 = 40;
const SYNC_TIMER: usize = 1;
/// What Windows told of a window (the event, the window), handed on by the
/// thread's message loop (see [`on_event`]).
const TOLD: u32 = WM_APP + 1;
const WINDOW_CLASS: PCWSTR = w!("VantaTasks");

// The shell hook's codes (winuser.h).
const HSHELL_WINDOWCREATED: usize = 1;
const HSHELL_WINDOWDESTROYED: usize = 2;
const HSHELL_WINDOWACTIVATED: usize = 4;
const HSHELL_REDRAW: usize = 6;
const HSHELL_LANGUAGE: usize = 8;
const HSHELL_WINDOWREPLACED: usize = 13;
const HSHELL_MONITORCHANGED: usize = 16;
const HSHELL_HIGHBIT: usize = 0x8000;
const HSHELL_FLASH: usize = HSHELL_REDRAW | HSHELL_HIGHBIT;
const HSHELL_RUDEAPPACTIVATED: usize = HSHELL_WINDOWACTIVATED | HSHELL_HIGHBIT;

/// What is called with the new model after a change.
type OnChange = Box<dyn FnMut(&Model)>;
/// Told a window's handle.
type OnWindow = RefCell<Option<Rc<dyn Fn(isize)>>>;

/// What a thread's watcher keeps. Each part is borrowed only for a moment
/// and never across a call that can pump messages: listing windows reads
/// their properties through COM, which may deliver an app's taskbar call
/// to us meanwhile.
#[derive(Default)]
struct Shared {
    window: Cell<Option<HWND>>,
    taskband: Cell<Option<HWND>>,
    hooks: RefCell<Vec<HWINEVENTHOOK>>,
    shell_message: Cell<u32>,
    tracker: RefCell<WindowTracker>,
    marks: RefCell<Marks>,
    model: RefCell<Model>,
    on_change: RefCell<Option<OnChange>>,
    /// Called when the keyboard's input language changes.
    on_language: RefCell<Option<Rc<dyn Fn()>>>,
    /// Called at once when a window starts minimising, and when the user
    /// begins to move or size one and has done so.
    on_minimizing: OnWindow,
    on_moving: OnWindow,
    on_moved: OnWindow,
    on_pressed: OnWindow,
    syncing: Cell<bool>,
    /// A read was asked for while one was going on.
    again: Cell<bool>,
    /// How many times the windows were listed.
    reads: Cell<u64>,
}

thread_local! {
    static SHARED: Shared = Shared::default();
}

/// Keeps this thread's [`Model`] up to date while it lives. One per thread,
/// which must pump messages and have COM initialised; dropping it stops
/// everything it started.
pub struct Watcher {
    /// Not `Send`: it lives on the thread it started on.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Watcher {
    /// Starts watching: the windows are read now, and again after every
    /// change Windows reports.
    ///
    /// # Errors
    ///
    /// When a watcher already runs on this thread, or Windows refuses the
    /// hidden window or the shell hook.
    pub fn start() -> Result<Self> {
        if SHARED.with(|s| s.window.get().is_some()) {
            return Err(Error::new(
                windows::Win32::Foundation::E_FAIL,
                "a window watcher already runs on this thread",
            ));
        }
        let window = hidden_window(WINDOW_CLASS, Some(tasks_proc))?;
        let watcher = Self {
            _thread: std::marker::PhantomData,
        };
        SHARED.with(|s| s.window.set(Some(window)));
        // SAFETY: A message name of ours, and our own window, registered
        // with the shell until `Drop` deregisters it.
        unsafe {
            let message = RegisterWindowMessageW(w!("SHELLHOOK"));
            SHARED.with(|s| s.shell_message.set(message));
            RegisterShellHookWindow(window).ok()?;
        }
        // Out of context: delivered through this thread's message loop; no
        // code of ours runs in other processes.
        let hook = |from, to| {
            // SAFETY: `on_event` is a plain function; the hook is undone in `Drop`.
            unsafe { SetWinEventHook(from, to, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT) }
        };
        let hooks = [
            hook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            hook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
            hook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            hook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
            hook(EVENT_SYSTEM_CAPTURESTART, EVENT_SYSTEM_CAPTURESTART),
        ];
        if hooks.iter().any(|h| h.is_invalid()) {
            crate::log("tasks: an event of the windows is not heard");
        }
        SHARED.with(|s| *s.hooks.borrow_mut() = hooks.to_vec());
        // SAFETY: No arguments.
        let front = unsafe { GetForegroundWindow() }.0 as isize;
        SHARED.with(|s| s.model.borrow_mut().front = front);
        sync();
        Ok(watcher)
    }

    /// The model as last read.
    #[must_use]
    pub fn model(&self) -> Model {
        SHARED.with(|s| s.model.borrow().clone())
    }

    /// How many times the windows were listed since the watcher started:
    /// once at the start, then once per burst of Windows' events.
    #[must_use]
    pub fn reads(&self) -> u64 {
        SHARED.with(|s| s.reads.get())
    }

    /// Calls `f` with the new model after every change.
    pub fn on_change(&self, f: impl FnMut(&Model) + 'static) {
        SHARED.with(|s| *s.on_change.borrow_mut() = Some(Box::new(f)));
    }

    /// Calls `f` when the keyboard's input language changes in the app in
    /// front (the shell's `HSHELL_LANGUAGE`).
    pub fn on_language(&self, f: impl Fn() + 'static) {
        SHARED.with(|s| *s.on_language.borrow_mut() = Some(Rc::new(f)));
    }

    /// Calls `f` with a window the moment it starts minimising, before the
    /// model is read again (the bar's minimise effect, `04` S1.9).
    pub fn on_minimizing(&self, f: impl Fn(isize) + 'static) {
        SHARED.with(|s| *s.on_minimizing.borrow_mut() = Some(Rc::new(f)));
    }

    /// Calls `f` with the window (or the part of one) in which a mouse
    /// button has just gone down: most take the mouse then, so as to hear
    /// of the button coming up (the bar's minimise effect, `04` S1.9).
    pub fn on_pressed(&self, f: impl Fn(isize) + 'static) {
        SHARED.with(|s| *s.on_pressed.borrow_mut() = Some(Rc::new(f)));
    }

    /// Calls `f` with a window the user begins to move or size.
    pub fn on_moving(&self, f: impl Fn(isize) + 'static) {
        SHARED.with(|s| *s.on_moving.borrow_mut() = Some(Rc::new(f)));
    }

    /// Calls `f` with a window the user has just moved or sized.
    pub fn on_moved(&self, f: impl Fn(isize) + 'static) {
        SHARED.with(|s| *s.on_moved.borrow_mut() = Some(Rc::new(f)));
    }

    /// Takes the calls apps make to their taskbar buttons (progress bars,
    /// overlay icons), while Windows' taskbar is hidden. `false` without a
    /// taskbar. Apps that make their taskbar list from now on call here.
    pub fn take_taskband(&self) -> bool {
        let window = match SHARED.with(|s| s.taskband.get()) {
            Some(window) => window,
            None => match hidden_window(taskband::WINDOW_CLASS, Some(taskband_proc)) {
                Ok(window) => {
                    SHARED.with(|s| s.taskband.set(Some(window)));
                    window
                }
                Err(_) => return false,
            },
        };
        taskband::claim(window)
    }

    /// Gives apps' taskbar calls back to Explorer and forgets every progress
    /// bar and overlay icon.
    pub fn give_back_taskband(&self) {
        let window = SHARED.with(|s| s.taskband.take());
        if let Some(window) = window {
            taskband::release(window);
            // SAFETY: Our own window.
            unsafe {
                let _ = DestroyWindow(window);
            }
        }
        let changed = SHARED.with(|s| {
            let mut marks = s.marks.borrow_mut();
            let had = !marks.progress.is_empty() || !marks.overlays.is_empty();
            marks.progress.clear();
            marks.overlays.clear();
            had
        });
        if changed {
            schedule();
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.give_back_taskband();
        let (window, hooks) = SHARED.with(|s| (s.window.take(), s.hooks.take()));
        // SAFETY: Our own hooks and window, each undone once.
        unsafe {
            for hook in hooks {
                let _ = UnhookWinEvent(hook);
            }
            if let Some(window) = window {
                let _ = DeregisterShellHookWindow(window);
                let _ = DestroyWindow(window);
            }
        }
        SHARED.with(|s| {
            s.tracker.take();
            s.marks.take();
            s.model.take();
            s.on_change.take();
            s.on_language.take();
            s.on_minimizing.take();
            s.on_moving.take();
            s.on_moved.take();
            s.on_pressed.take();
            s.reads.set(0);
        });
    }
}

/// A window of ours that is never shown and only takes messages.
fn hidden_window(
    class: PCWSTR,
    proc: windows::Win32::UI::WindowsAndMessaging::WNDPROC,
) -> Result<HWND> {
    // SAFETY: The class is registered once per name (a second registration
    // fails harmlessly); the window is destroyed by its owner.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: proc,
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WINDOW_EX_STYLE::default(),
            class,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
}

/// Reads the windows once a burst of events is over.
fn schedule() {
    if let Some(window) = SHARED.with(|s| s.window.get()) {
        // SAFETY: A one-shot timer on our own window, killed when it fires.
        unsafe {
            SetTimer(Some(window), SYNC_TIMER, SYNC_DELAY_MS, None);
        }
    }
}

/// Lists the windows again and tells of a changed model.
fn sync() {
    if SHARED.with(|s| s.syncing.replace(true)) {
        SHARED.with(|s| s.again.set(true));
        return;
    }
    loop {
        // Borrowed for the listing only: no other part is held meanwhile.
        let listed = SHARED.with(|s| {
            s.reads.set(s.reads.get() + 1);
            let mut tracker = s.tracker.borrow_mut();
            tracker
                .list_with_workspaces(true)
                .into_iter()
                .map(|window| {
                    let elsewhere =
                        tracker::cloak_state(HWND(window.hwnd as *mut _)) == DWM_CLOAKED_SHELL;
                    Listed { window, elsewhere }
                })
                .collect::<Vec<_>>()
        });
        let changed = SHARED.with(|s| {
            let mut marks = s.marks.borrow_mut();
            let alive = |hwnd: isize| listed.iter().any(|l| l.window.hwnd == hwnd);
            marks.attention.retain(alive);
            marks.progress.retain(|hwnd, _| alive(*hwnd));
            marks.overlays.retain(|hwnd, _| alive(*hwnd));
            let next = arrange(&s.model.borrow(), &listed, &marks);
            drop(marks);
            let changed = *s.model.borrow() != next;
            if changed {
                *s.model.borrow_mut() = next;
            }
            changed
        });
        if changed {
            tell();
        }
        if !SHARED.with(|s| s.again.replace(false)) {
            break;
        }
    }
    SHARED.with(|s| s.syncing.set(false));
}

/// Calls the change callback, with nothing borrowed meanwhile.
fn tell() {
    let (callback, mut model) = SHARED.with(|s| (s.on_change.take(), s.model.borrow().clone()));
    // Without one: it is being told, and looks again itself.
    let Some(mut callback) = callback else {
        return;
    };
    loop {
        callback(&model);
        // Windows' messages came in meanwhile: what changed is told too.
        let now = SHARED.with(|s| s.model.borrow().clone());
        if now == model {
            break;
        }
        model = now;
    }
    SHARED.with(|s| {
        let mut slot = s.on_change.borrow_mut();
        if slot.is_none() {
            *slot = Some(callback);
        }
    });
}

/// The window an attention request is measured against: the one in front,
/// unless Windows still names a minimised one (Muelle's
/// `active_attention_window`).
fn active_window() -> isize {
    // SAFETY: Read-only queries.
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid() || IsIconic(front).as_bool() {
            0
        } else {
            front.0 as isize
        }
    }
}

fn is_tracked(hwnd: isize) -> bool {
    SHARED.with(|s| s.model.borrow().windows().any(|window| window.hwnd == hwnd))
}

unsafe extern "system" fn tasks_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_TIMER && w.0 == SYNC_TIMER {
        // SAFETY: Our own window's timer.
        unsafe {
            let _ = KillTimer(Some(hwnd), SYNC_TIMER);
        }
        sync();
        return LRESULT(0);
    }
    if msg == TOLD {
        told(w.0 as u32, l.0);
        return LRESULT(0);
    }
    if msg != 0 && msg == SHARED.with(|s| s.shell_message.get()) {
        let window = l.0;
        match w.0 {
            HSHELL_FLASH => {
                let asked = SHARED.with(|s| {
                    s.marks
                        .borrow_mut()
                        .attention
                        .request(window, active_window())
                });
                if asked {
                    schedule();
                }
            }
            HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED => acknowledge(window),
            HSHELL_LANGUAGE => {
                let f = SHARED.with(|s| s.on_language.borrow().clone());
                if let Some(f) = f {
                    f();
                }
            }
            // Terminals and browsers retitle their windows many times a
            // minute: only a window not listed yet (its title came late)
            // needs a new read.
            HSHELL_REDRAW => {
                if !is_tracked(window) {
                    schedule();
                }
            }
            HSHELL_WINDOWCREATED
            | HSHELL_WINDOWDESTROYED
            | HSHELL_WINDOWREPLACED
            | HSHELL_MONITORCHANGED => schedule(),
            _ => {}
        }
        return LRESULT(0);
    }
    // SAFETY: Default handling for our own window.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// `hwnd` was activated: its request for attention is answered.
/// `hwnd` came in front: told at once, the windows not listed again.
fn came_forward(hwnd: isize) {
    let changed = SHARED.with(|s| {
        let mut model = s.model.borrow_mut();
        model.front != hwnd && {
            model.front = hwnd;
            true
        }
    });
    if changed {
        tell();
    }
    // A browser may name its window's profile after opening it: looked at
    // again here, as in Muelle.
    let named = SHARED.with(|s| {
        let tracker = s.tracker.try_borrow_mut();
        tracker.is_ok_and(|mut tracker| tracker.refresh_browser(hwnd))
    });
    if named {
        schedule();
    }
}

fn acknowledge(hwnd: isize) {
    if SHARED.with(|s| s.marks.borrow_mut().attention.acknowledge(hwnd)) {
        schedule();
    }
}

/// Windows calls it whenever this thread looks for messages, in the middle of
/// a call to another program too: UI Automation letting go of a window while a
/// screen reader listens. Whoever made that call may hold what the callbacks
/// need, so they hear of it from the loop.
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
    if event == EVENT_SYSTEM_FOREGROUND {
        tracker::came_to_front(hwnd.0 as isize);
    }
    // The bar itself, its menus and the island are nobody's app.
    if tracker::is_ours(hwnd) && !tracker::takes_a_button(hwnd) {
        return;
    }
    if let Some(window) = SHARED.with(|s| s.window.get()) {
        // SAFETY: a message to our own window: two numbers.
        let sent = unsafe {
            PostMessageW(
                Some(window),
                TOLD,
                WPARAM(event as usize),
                LPARAM(hwnd.0 as isize),
            )
        };
        if sent.is_err() {
            // Too many wait: the windows are read once they are through.
            schedule();
        }
    }
}

/// `event` happened to `hwnd`: the callbacks are told, or the windows read
/// again.
fn told(event: u32, hwnd: isize) {
    if event == EVENT_SYSTEM_FOREGROUND {
        acknowledge(hwnd);
        came_forward(hwnd);
    } else if event == EVENT_SYSTEM_CAPTURESTART {
        let pressed = SHARED.with(|s| s.on_pressed.borrow().clone());
        if let Some(f) = pressed {
            f(hwnd);
        }
    } else if event == EVENT_SYSTEM_MOVESIZESTART {
        let moving = SHARED.with(|s| s.on_moving.borrow().clone());
        if let Some(f) = moving {
            f(hwnd);
        }
    } else if event == EVENT_SYSTEM_MOVESIZEEND {
        let moved = SHARED.with(|s| s.on_moved.borrow().clone());
        if let Some(f) = moved {
            f(hwnd);
        }
    } else {
        if event == EVENT_SYSTEM_MINIMIZESTART {
            let minimizing = SHARED.with(|s| s.on_minimizing.borrow().clone());
            if let Some(f) = minimizing {
                f(hwnd);
            }
        }
        // Minimised or restored; cloaked or uncloaked (a virtual desktop
        // switch cloaks many at once: the delay makes it one read).
        schedule();
    }
}

unsafe extern "system" fn taskband_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let target = w.0 as isize;
    if msg == taskband::SET_OVERLAY_ICON {
        // Copied now: the app may destroy its icon once this returns.
        let overlay = (l.0 != 0)
            // SAFETY: The app's icon, alive for this call; the copy is ours.
            .then(|| unsafe { CopyIcon(HICON(l.0 as *mut _)) }.ok())
            .flatten()
            .map(|icon| Overlay(Rc::new(Icon(icon))));
        SHARED.with(|s| {
            let mut marks = s.marks.borrow_mut();
            match overlay {
                Some(overlay) => {
                    marks.overlays.insert(target, overlay);
                }
                None => {
                    marks.overlays.remove(&target);
                }
            }
        });
        schedule();
        return LRESULT(0);
    }
    if msg == taskband::SET_PROGRESS_VALUE || msg == taskband::SET_PROGRESS_STATE {
        // Apps repeat the same value many times a second: only a change
        // asks for a read.
        let changed = SHARED.with(|s| {
            let mut marks = s.marks.borrow_mut();
            let current = marks.progress.get(&target).copied();
            let next = if msg == taskband::SET_PROGRESS_VALUE {
                Some(Progress::with_value(current, l.0))
            } else {
                Progress::with_state(current, l.0)
            };
            if next == current {
                return false;
            }
            match next {
                Some(progress) => marks.progress.insert(target, progress),
                None => marks.progress.remove(&target),
            };
            true
        });
        if changed {
            schedule();
        }
        return LRESULT(0);
    }
    if taskband::CALLS.contains(&msg) {
        // Thumbnail buttons, tabs: nothing shows them while Windows'
        // taskbar is hidden. Answered with success.
        return LRESULT(0);
    }
    // SAFETY: Default handling for our own window.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(hwnd: isize, app: &str) -> Listed {
        Listed {
            window: TrackedWindow {
                hwnd,
                app_id: app.into(),
                minimized: false,
            },
            elsewhere: false,
        }
    }

    fn ids(model: &Model) -> Vec<(String, Vec<isize>)> {
        model
            .apps
            .iter()
            .map(|app| {
                (
                    app.id.clone(),
                    app.windows.iter().map(|window| window.hwnd).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn windows_group_by_app_in_the_order_they_first_appeared() {
        let marks = Marks::default();
        let first = arrange(
            &Model::default(),
            &[listed(1, "a"), listed(2, "b"), listed(3, "a")],
            &marks,
        );
        assert_eq!(
            ids(&first),
            [("a".into(), vec![1, 3]), ("b".into(), vec![2])]
        );
        // Listed in another order later (another window in front): each
        // keeps its place; a new window and a new app go last.
        let later = arrange(
            &first,
            &[
                listed(2, "b"),
                listed(4, "c"),
                listed(3, "a"),
                listed(5, "a"),
                listed(1, "a"),
            ],
            &marks,
        );
        assert_eq!(
            ids(&later),
            [
                ("a".into(), vec![1, 3, 5]),
                ("b".into(), vec![2]),
                ("c".into(), vec![4])
            ]
        );
        // An app whose last window closed is gone; one that opens again
        // goes last.
        let closed = arrange(&later, &[listed(4, "c")], &marks);
        assert_eq!(ids(&closed), [("c".into(), vec![4])]);
        let again = arrange(&closed, &[listed(6, "a"), listed(4, "c")], &marks);
        assert_eq!(ids(&again), [("c".into(), vec![4]), ("a".into(), vec![6])]);
    }

    #[test]
    fn a_window_carries_its_marks_and_its_state() {
        let mut marks = Marks::default();
        assert!(marks.attention.request(2, 0));
        marks.progress.insert(
            1,
            Progress {
                state: taskband::ProgressState::Paused,
                fraction: 0.5,
            },
        );
        let mut minimized = listed(1, "a");
        minimized.window.minimized = true;
        let mut away = listed(2, "a");
        away.elsewhere = true;
        let model = arrange(&Model::default(), &[minimized, away], &marks);
        let [one, two] = &model.apps[0].windows[..] else {
            panic!("two windows: {model:?}");
        };
        assert!(one.minimized && !one.elsewhere && !one.flashing);
        assert_eq!(
            one.progress.map(|p| p.state),
            Some(taskband::ProgressState::Paused)
        );
        assert!(!two.minimized && two.elsewhere && two.flashing && two.progress.is_none());
        assert_eq!(model.app_of(2).map(|app| app.id.as_str()), Some("a"));
        assert!(model.app_of(3).is_none());
    }

    /// A window that got its browser's profile after it was listed was never
    /// asked again.
    #[test]
    fn a_browser_s_window_is_asked_again_when_it_comes_to_the_front() {
        use windows::Win32::Storage::EnhancedStorage::{
            PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand,
        };
        use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::Shell::PropertiesSystem::{
            IPropertyStore, SHGetPropertyStoreForWindow,
        };
        let chrome = r"c:\program files\google\chrome\application\chrome.exe";
        // SAFETY: this test thread's apartment and its own window, never
        // shown; it goes with the thread.
        let hwnd = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("VANTA late profile"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        let window = hwnd.0 as isize;
        let id = || SHARED.with(|s| s.tracker.borrow_mut().ids().get(&window).cloned());
        SHARED.with(|s| {
            let mut tracker = s.tracker.borrow_mut();
            tracker.ids().insert(window, chrome.to_owned());
        });
        came_forward(window);
        assert_eq!(id().as_deref(), Some(chrome));
        let command = format!("\"{chrome}\" --profile-directory=Default");
        // SAFETY: the properties of the test's own window.
        unsafe {
            let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).unwrap();
            let set = |key, value: &str| store.SetValue(key, &PROPVARIANT::from(value));
            set(&PKEY_AppUserModel_ID, "Chrome").unwrap();
            set(&PKEY_AppUserModel_RelaunchCommand, &command).unwrap();
        }
        came_forward(window);
        let browser = id().and_then(|id| crate::browser_profiles::default_of(&id));
        assert_eq!(browser.as_deref(), Some(chrome));
        // SAFETY: the test's own window.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    /// Windows may call the hook in the middle of a call of the app's own,
    /// with what the callbacks need held: they hear of it from the loop, in
    /// the order it happened.
    #[test]
    fn what_windows_tells_is_heard_from_the_loop_only() {
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, MSG, PM_REMOVE,
        };
        let window = hidden_window(WINDOW_CLASS, Some(tasks_proc)).unwrap();
        SHARED.with(|s| s.window.set(Some(window)));
        let heard: Rc<RefCell<Vec<(&str, isize)>>> = Rc::default();
        SHARED.with(|s| {
            let (front, small, moved) = (Rc::clone(&heard), Rc::clone(&heard), Rc::clone(&heard));
            *s.on_change.borrow_mut() = Some(Box::new(move |m| {
                front.borrow_mut().push(("front", m.front))
            }));
            *s.on_minimizing.borrow_mut() =
                Some(Rc::new(move |h| small.borrow_mut().push(("small", h))));
            *s.on_moved.borrow_mut() =
                Some(Rc::new(move |h| moved.borrow_mut().push(("moved", h))));
        });
        // No window has these numbers: nobody's of VANTA's.
        let tell = |event, hwnd: isize| {
            // SAFETY: the hook's own function, as Windows calls it.
            unsafe {
                on_event(
                    HWINEVENTHOOK::default(),
                    event,
                    HWND(hwnd as *mut _),
                    OBJID_WINDOW.0,
                    0,
                    0,
                    0,
                );
            }
        };
        let held = heard.borrow_mut();
        tell(EVENT_SYSTEM_MOVESIZEEND, 0x7fff_0001);
        tell(EVENT_SYSTEM_FOREGROUND, 0x7fff_0003);
        tell(EVENT_SYSTEM_MINIMIZESTART, 0x7fff_0005);
        assert!(held.is_empty());
        drop(held);
        let mut msg = MSG::default();
        // SAFETY: this window's own messages.
        unsafe {
            while PeekMessageW(&mut msg, Some(window), TOLD, TOLD, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        assert_eq!(
            *heard.borrow(),
            [
                ("moved", 0x7fff_0001),
                ("front", 0x7fff_0003),
                ("small", 0x7fff_0005)
            ]
        );
        SHARED.with(|s| s.window.set(None));
        // SAFETY: the test's own window.
        unsafe {
            let _ = DestroyWindow(window);
        }
    }

    #[test]
    fn the_shell_hook_codes_are_windows_own() {
        // winuser.h: HSHELL_FLASH (HSHELL_REDRAW|HSHELL_HIGHBIT) and
        // HSHELL_RUDEAPPACTIVATED (HSHELL_WINDOWACTIVATED|HSHELL_HIGHBIT).
        assert_eq!(HSHELL_FLASH, 0x8006);
        assert_eq!(HSHELL_RUDEAPPACTIVATED, 0x8004);
    }
}
