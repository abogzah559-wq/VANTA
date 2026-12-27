//! The UI thread: the compositor, the graphics device, every window and the
//! message loop.
//!
//! One thread per process owns all of them (`01` §3). It has a
//! `DispatcherQueue`, which the compositor needs, and background threads
//! post closures to it through a [`Poster`]. The loop sleeps until a
//! message, a posted closure or a lost graphics device wakes it: there is
//! no timer and no frame clock.
//!
//! `#![allow(unsafe_code)]`: the thread set-up and the message loop are
//! Win32 calls with no safe wrapper.
#![allow(unsafe_code)]

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use windows::core::{Error, Result};
use windows::Foundation::TypedEventHandler;
use windows::System::{DispatcherQueue, DispatcherQueueController, DispatcherQueueHandler};
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, RPC_E_WRONG_THREAD, WAIT_OBJECT_0};
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
use windows::Win32::System::SystemServices::{
    HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION,
};
use windows::Win32::System::Threading::INFINITE;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, RoInitialize, DQTAT_COM_NONE,
    DQTYPE_THREAD_CURRENT, RO_INIT_SINGLETHREADED,
};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetInputState, MsgWaitForMultipleObjectsEx, PeekMessageW, PostQuitMessage,
    TranslateMessage, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WM_QUIT,
};
use windows::UI::Composition::Compositor;

use crate::device::{Device, MakeD3d};
use crate::glass::Glass;
use crate::motion::Motion;
use crate::surface::Surfaces;
use crate::text::Text;
use crate::window::WindowInner;

/// How often a failed device recovery is tried again (only while it
/// keeps failing).
const RETRY: Duration = Duration::from_secs(1);

/// Keeps COM up in this process for good. The bindings keep a WinRT
/// class's factory once they have made it (the compositor's among them),
/// and COM tears the factories down when the last thread using it ends:
/// a UI thread made after an earlier one ended crashed making its
/// compositor (measured). Keeping the multithreaded apartment in use is
/// what Windows provides for this.
fn keep_com() {
    static KEPT: Once = Once::new();
    KEPT.call_once(|| {
        // SAFETY: no pointers; the usage is never given back, so its
        // cookie is not needed. On failure things stay as they were.
        let _ = unsafe { CoIncrementMTAUsage() };
    });
}

/// The queue of the UI's thread, and what made it. An earlier UI's is used
/// on (nothing made it here) while something still holds it, such as a
/// thread that will post what it reads: Windows makes no second one.
struct Queue {
    queue: DispatcherQueue,
    _made: Option<DispatcherQueueController>,
}

impl Queue {
    fn of_this_thread() -> Result<Self> {
        let options = DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        };
        // SAFETY: the options live through the call.
        match unsafe { CreateDispatcherQueueController(options) } {
            Ok(made) => Ok(Self {
                queue: made.DispatcherQueue()?,
                _made: Some(made),
            }),
            Err(e) if e.code() == RPC_E_WRONG_THREAD => Ok(Self {
                queue: DispatcherQueue::GetForCurrentThread().map_err(|_| e)?,
                _made: None,
            }),
            Err(e) => Err(e),
        }
    }
}

thread_local! {
    static CURRENT: RefCell<Weak<Ui>> = const { RefCell::new(Weak::new()) };
}

/// Runs `f`, everything a program does with windows, on a thread of its
/// own, and returns once it is done. What a thread keeps for itself
/// (`thread_local!`) goes as it ends; on a program's first thread that is
/// after Windows ended all the others, and Direct3D let go of then ends
/// the program with an exception: it waits for threads that are gone.
pub fn on_its_own_thread<T: Send>(f: impl FnOnce() -> T + Send) -> std::io::Result<T> {
    std::thread::scope(|s| {
        let ui = std::thread::Builder::new().name("vanta-ui".into());
        match ui.spawn_scoped(s, f)?.join() {
            Ok(done) => Ok(done),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

/// Has the heaps give Windows what they keep ready for the next request;
/// for when windows went, which leave far more of it than they were given
/// to use again.
pub fn give_memory_back() -> Result<()> {
    let how = HEAP_OPTIMIZE_RESOURCES_INFORMATION {
        Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,
        Flags: 0,
    };
    // SAFETY: the information is read during the call, with its size; no
    // heap named means all of them.
    unsafe {
        HeapSetInformation(
            None,
            HeapOptimizeResources,
            Some(std::ptr::from_ref(&how).cast()),
            size_of_val(&how),
        )
    }
}

/// Tells [`Ui::on_error`] of an error there is nobody to hand to (a
/// timer's, an animation's end).
pub(crate) fn tell<T>(done: Result<T>) {
    if let (Err(e), Some(ui)) = (done, Ui::current()) {
        ui.report(&e);
    }
}

/// Called with errors the loop cannot return (a failed recovery).
pub type OnError = Box<dyn Fn(&Error)>;

/// The UI thread's state. Made on the thread that will run the loop, and
/// never leaves it.
pub struct Ui {
    pub(crate) windows: RefCell<HashMap<isize, Weak<WindowInner>>>,
    surfaces: Surfaces,
    compositor: Compositor,
    motion: Rc<Motion>,
    /// Made on first use; goes before the compositor.
    glass: OnceCell<Rc<Glass>>,
    /// Closures waiting for an event handler of this thread (handlers
    /// must be `Send`; they carry the key).
    held: RefCell<HashMap<u64, Box<dyn FnOnce()>>>,
    next_held: Cell<u64>,
    /// Dropped after everything made on its thread (fields drop in this
    /// order): the compositor must go while its queue is still there.
    queue: Queue,
    /// A recovery failed and is tried again every [`RETRY`].
    retry: Cell<bool>,
    on_error: RefCell<Option<OnError>>,
    errors: Cell<u64>,
    text: OnceCell<Rc<Text>>,
    /// The accent the widgets take where no theme gives one.
    accent: Cell<crate::tokens::Color>,
    /// The user's size for windows, times their monitor's scale.
    zoom: Cell<f32>,
}

impl Ui {
    /// Makes the current thread the UI thread, with the default device.
    pub fn new() -> Result<Rc<Self>> {
        Self::on(Device::new)
    }

    /// Makes the current thread the UI thread; Direct3D devices come from
    /// `make` (a test passes one it can remove).
    pub fn with(make: MakeD3d) -> Result<Rc<Self>> {
        Self::on(|compositor| Device::with(compositor, make))
    }

    fn on(device: impl FnOnce(&Compositor) -> Result<Device>) -> Result<Rc<Self>> {
        keep_com();
        // SAFETY: thread set-up calls with no pointers.
        unsafe {
            match RoInitialize(RO_INIT_SINGLETHREADED) {
                // The thread already has an apartment: keep it.
                Err(e) if e.code() == RPC_E_CHANGED_MODE => {}
                other => other?,
            }
            // Windows made on this thread follow each monitor's scale,
            // whatever the process default is.
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let queue = Queue::of_this_thread()?;
        let compositor = Compositor::new()?;
        let device = Rc::new(device(&compositor)?);
        let motion = Rc::new(Motion::new(compositor.clone()));
        let ui = Rc::new(Self {
            windows: RefCell::default(),
            surfaces: Surfaces::new(device),
            compositor,
            queue,
            retry: Cell::new(false),
            on_error: RefCell::new(None),
            errors: Cell::new(0),
            text: OnceCell::new(),
            motion,
            glass: OnceCell::new(),
            held: RefCell::default(),
            next_held: Cell::new(0),
            accent: Cell::new(crate::tokens::ACCENT_DEFAULT),
            zoom: Cell::new(1.0),
        });
        CURRENT.with(|c| *c.borrow_mut() = Rc::downgrade(&ui));
        crate::glass::read_contrast();
        Ok(ui)
    }

    /// The accent widgets take where no theme gives one: the user's, or
    /// [`crate::tokens::ACCENT_DEFAULT`].
    pub fn accent(&self) -> crate::tokens::Color {
        self.accent.get()
    }

    /// The accent from now on (`None`: the default): views made after take
    /// it; those shown are built again by their owners.
    pub fn set_accent(&self, accent: Option<crate::tokens::Color>) {
        self.accent
            .set(accent.unwrap_or(crate::tokens::ACCENT_DEFAULT));
    }

    /// The user's size for windows ([`Ui::set_zoom`]), 1 at first.
    pub fn zoom(&self) -> f32 {
        self.zoom.get()
    }

    /// Windows are drawn `zoom` times their monitor's scale from now on:
    /// those there are, at once, and those made after, with their popups.
    /// Not what has a size of its own: a [`crate::Window::bar`], an
    /// overlay, an island, a window made at a scale of its own.
    pub fn set_zoom(&self, zoom: f32) {
        if self.zoom.replace(zoom) == zoom {
            return;
        }
        let windows: Vec<_> = self
            .windows
            .borrow()
            .values()
            .filter_map(Weak::upgrade)
            .collect();
        for w in windows {
            w.set_zoom(zoom);
        }
    }

    /// The UI thread's state, on the UI thread; none once the thread is
    /// ending (a timer Windows fires as COM is let go finds none).
    pub fn current() -> Option<Rc<Self>> {
        CURRENT.try_with(|c| c.borrow().upgrade()).ok().flatten()
    }

    pub fn compositor(&self) -> &Compositor {
        &self.compositor
    }

    pub fn device(&self) -> &Rc<Device> {
        self.surfaces.device()
    }

    pub fn surfaces(&self) -> &Surfaces {
        &self.surfaces
    }

    /// The fonts and text layouts of this thread, loaded on first use.
    pub fn text(&self) -> Result<Rc<Text>> {
        if let Some(text) = self.text.get() {
            return Ok(Rc::clone(text));
        }
        let text = Text::new()?;
        let _ = self.text.set(Rc::clone(&text));
        Ok(text)
    }

    /// The glass of this thread: shared brushes and whether glass can be
    /// drawn, made on first use.
    pub fn glass(&self) -> Result<Rc<Glass>> {
        if let Some(glass) = self.glass.get() {
            return Ok(Rc::clone(glass));
        }
        let glass = Rc::new(Glass::new(self)?);
        let _ = self.glass.set(Rc::clone(&glass));
        Ok(glass)
    }

    /// The glass of this thread, if it was made.
    pub fn glass_made(&self) -> Option<Rc<Glass>> {
        self.glass.get().cloned()
    }

    /// The motion of this thread: animations and reduced motion.
    pub fn motion(&self) -> &Rc<Motion> {
        &self.motion
    }

    /// Runs `f` on this thread after `delay`, once.
    pub fn after(&self, delay: Duration, f: impl FnOnce() + 'static) -> Result<()> {
        let timer = self.queue.queue.CreateTimer()?;
        timer.SetInterval(delay.into())?;
        timer.SetIsRepeating(false)?;
        // The timer is kept with `f` until it fires.
        let keep = timer.clone();
        let key = self.hold(Box::new(move || {
            drop(keep);
            f();
        }));
        timer.Tick(&TypedEventHandler::new(move |_, _| {
            Ui::fire(key);
            Ok(())
        }))?;
        timer.Start()
    }

    /// Whether the user's input waits for this thread: work that can wait
    /// lets it go first.
    pub fn input_waits(&self) -> bool {
        // SAFETY: no pointers.
        unsafe { GetInputState() }.as_bool()
    }

    /// Runs `f` on this thread once the compositor has taken what was
    /// changed so far to the screen: well after the change when it is busy
    /// (a slow computer's first window), or when this thread is.
    pub fn when_shown(&self, f: impl FnOnce() + 'static) -> Result<()> {
        let poster = self.poster()?;
        let commit = self.compositor().RequestCommitAsync()?;
        let key = self.hold(Box::new(f));
        commit.when(move |_| {
            poster.post_quiet(move || Ui::fire(key));
        })
    }

    /// Keeps `f` for [`Ui::fire`].
    fn hold(&self, f: Box<dyn FnOnce()>) -> u64 {
        let key = self.next_held.get();
        self.next_held.set(key + 1);
        self.held.borrow_mut().insert(key, f);
        key
    }

    /// Runs what [`Ui::hold`] kept under `key`, on the UI thread.
    fn fire(key: u64) {
        if let Some(ui) = Ui::current() {
            let f = ui.held.borrow_mut().remove(&key);
            if let Some(f) = f {
                f();
                ui.access_changed();
            }
        }
    }

    /// What a timer or a post ran may have changed the widgets of any
    /// window, with no input: UI Automation reads them again.
    fn access_changed(&self) {
        for w in self.live_windows() {
            w.access_changed();
        }
    }

    /// As [`Ui::access_changed`], without telling clients (see
    /// [`Poster::post_quiet`]).
    fn access_stale(&self) {
        for w in self.live_windows() {
            w.access_stale();
        }
    }

    fn live_windows(&self) -> Vec<Rc<WindowInner>> {
        self.windows
            .borrow()
            .values()
            .filter_map(Weak::upgrade)
            .collect()
    }

    /// Where errors the loop cannot return go.
    pub fn on_error(&self, f: OnError) {
        *self.on_error.borrow_mut() = Some(f);
    }

    /// Posts closures to this thread from any thread.
    pub fn poster(&self) -> Result<Poster> {
        Ok(Poster(self.queue.queue.clone()))
    }

    /// Ends [`Ui::run`] once the messages already queued are handled.
    pub fn quit(&self) {
        // SAFETY: no pointers.
        unsafe { PostQuitMessage(0) };
    }

    /// Replaces a lost graphics device and paints every surface again.
    /// True when the device had been lost.
    pub fn check_device(&self) -> Result<bool> {
        match self.device().recover_if_lost() {
            Ok(replaced) => {
                self.retry.set(false);
                if replaced {
                    self.surfaces.redraw_all()?;
                }
                Ok(replaced)
            }
            Err(e) => {
                self.retry.set(true);
                Err(e)
            }
        }
    }

    /// How many errors were told so far (tests: a window that lacks
    /// something says so nowhere else).
    pub fn errors(&self) -> u64 {
        self.errors.get()
    }

    pub(crate) fn report(&self, e: &Error) {
        self.errors.set(self.errors.get() + 1);
        if let Some(f) = self.on_error.borrow().as_ref() {
            f(e);
        }
    }

    /// Runs the loop until [`Ui::quit`].
    pub fn run(&self) -> Result<()> {
        while self.step(None)? {}
        Ok(())
    }

    /// Runs the loop until `done` is true (true), the time is up or the
    /// loop was quit (false).
    pub fn run_until(&self, done: impl Fn() -> bool, limit: Duration) -> Result<bool> {
        let end = Instant::now() + limit;
        while !done() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() || !self.step(Some(left))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Waits for messages, posted closures or a lost device, up to `limit`,
    /// and handles what arrived. False after [`Ui::quit`].
    fn step(&self, limit: Option<Duration>) -> Result<bool> {
        let mut wait = limit.map_or(INFINITE, |d| {
            d.as_millis().min(u128::from(INFINITE - 1)) as u32
        });
        if self.retry.get() {
            wait = wait.min(RETRY.as_millis() as u32);
        }
        let removed = [self.device().removed_event()];
        // SAFETY: the handle lives until the device is replaced, which only
        // happens on this thread after the wait.
        let woke = unsafe {
            MsgWaitForMultipleObjectsEx(Some(&removed), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if woke == WAIT_OBJECT_0 || self.retry.get() {
            if let Err(e) = self.check_device() {
                self.report(&e);
            }
        }
        let mut msg = MSG::default();
        // SAFETY: `msg` is a valid out slot; messages are dispatched on the
        // thread that owns their windows.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return Ok(false);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        Ok(true)
    }
}

/// Posts closures to the UI thread; can be sent to any thread.
#[derive(Clone)]
pub struct Poster(DispatcherQueue);

impl Poster {
    /// Runs `f` on the UI thread. False when the UI thread is gone.
    pub fn post(&self, f: impl FnOnce() + Send + 'static) -> bool {
        self.enqueue(f, true)
    }

    /// As [`Poster::post`], for what changes on its own and often (a
    /// reading a second): UI Automation's clients are not told what `f`
    /// changed; they read it as it is when they next ask. What lays a
    /// window out again is still told (`Window::set_targets`).
    pub fn post_quiet(&self, f: impl FnOnce() + Send + 'static) -> bool {
        self.enqueue(f, false)
    }

    fn enqueue(&self, f: impl FnOnce() + Send + 'static, tell: bool) -> bool {
        // The handler may be called once; it owns `f` until then.
        let f = Mutex::new(Some(f));
        let handler = DispatcherQueueHandler::new(move || {
            let f = f.lock().map(|mut f| f.take()).unwrap_or(None);
            if let Some(f) = f {
                f();
                if let Some(ui) = Ui::current() {
                    if tell {
                        ui.access_changed();
                    } else {
                        ui.access_stale();
                    }
                }
            }
            Ok(())
        });
        self.0.TryEnqueue(&handler).unwrap_or(false)
    }
}
