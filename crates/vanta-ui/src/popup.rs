//! Windows of their own for what floats over a window (`03` F1.11): its
//! menus, its tooltip and its toasts.
//!
//! A [`PopupWindow`] is owned by its window (always above it, gone with
//! it, without a taskbar button) and topmost, as Windows' menus, tooltips
//! and notifications are. It never takes the activation: the keys stay
//! with its window. It shows a part of its window's tree, the part shown
//! apart ([`Tree::set_apart`]; [`Scene::show_apart`] puts its visual in
//! [`PopupWindow::host`], in the window's DIPs), where it really is beside
//! the window: the pointer on it goes to its window's input at that point,
//! as if the window reached there.
//!
//! As Muelle's dock, it is two windows: one shows the plate with room
//! around it for its shadows ([`ROOM`]) and lets the pointer through to
//! what is under it; one over the plate, which shows nothing, takes the
//! pointer ([`Pass::Takes`]; a tooltip has none).
//!
//! Its glass shows what is behind it ([`crate::glass::Backdrop::Host`]).
//! It is drawn at its window's scale and shown at its monitor's: on a
//! monitor of another scale (a window across two) its DIPs keep their
//! size there.
//!
//! [`place`] puts a popup by an element, beside an item or at a point as
//! Windows puts its own menus (`CalculatePopupWindowPosition`): inside the
//! work area of the anchor's monitor, on the other side of the element
//! when there is no room; from a point (a context menu), over it when
//! there is no room under it and only back inside along the line, as
//! `TrackPopupMenuEx` puts one (measured). The anchor's monitor is the one
//! the element is on: the point under an element at a monitor's foot is
//! already on the monitor below it, if there is one. [`corner`] puts it at the end
//! of the work area's foot (the toasts). A window's popups are stacked
//! toasts first, then menus in the order they were raised, then the
//! tooltip.
//!
//! A plate that travels (the bar's window previews, which go from app to
//! app) is given the frame it may reach ([`PopupWindow::reach`]): the
//! window that shows it covers that too, the one that takes the pointer
//! only the plate.
//!
//! To UI Automation the window that takes the pointer is the root of the
//! popup's part, which its window's own root leaves out; Windows lists it
//! under its owner, as it lists every owned window.
//!
//! `#![allow(unsafe_code)]`: window creation and placement are Win32
//! calls with no safe wrapper.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::OnceLock;

use windows::core::{w, Interface, Result, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CalculatePopupWindowPosition, CreateWindowExW, DefWindowProcW, DestroyWindow, IsWindow,
    LoadCursorW, RegisterClassExW, SetWindowDisplayAffinity, SetWindowPos, ShowWindow, HTCLIENT,
    HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SW_HIDE, SW_SHOWNOACTIVATE, TPM_CENTERALIGN, TPM_HORIZONTAL, TPM_LEFTALIGN, TPM_RIGHTALIGN,
    TPM_TOPALIGN, TPM_VERTICAL, TPM_WORKAREA, TRACK_POPUP_MENU_FLAGS, WDA_EXCLUDEFROMCAPTURE,
    WDA_NONE, WINDOW_EX_STYLE, WM_CAPTURECHANGED, WM_CONTEXTMENU, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_GETOBJECT, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::UI::Composition::ContainerVisual;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows_numerics::Vector3;

use crate::layout::{NodeId, Rect, Size};
use crate::tokens::shadow::AMBIENT;
use crate::ui::Ui;
use crate::window::{Window, WindowInner};
#[cfg(doc)]
use crate::{layout::Tree, scene::Scene};

const CLASS: PCWSTR = w!("vanta-ui.popup");

/// The room around a popup's plate for its shadows, DIPs: the ambient
/// layer's blur and drop.
pub const ROOM: f32 = AMBIENT.blur + AMBIENT.y;

/// The smallest frame holding both.
fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(
        x,
        y,
        (a.x + a.w).max(b.x + b.w) - x,
        (a.y + a.h).max(b.y + b.h) - y,
    )
}

/// The pointer left the client area (winuser.h's `WM_MOUSELEAVE`).
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Whether a popup takes the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// Over its plate (a menu, a toast).
    Takes,
    /// Never: it goes to what is under it (a tooltip).
    Through,
}

/// Where a popup is among its window's: a higher one is above.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Band {
    Toast,
    Menu,
    Tip,
}

/// A window of its own for what floats over a window (see the module).
/// Cloning gives another handle to the same one; it goes with the last.
#[derive(Clone)]
pub struct PopupWindow(Rc<PopupInner>);

pub(crate) struct PopupInner {
    owner: Weak<WindowInner>,
    band: Band,
    /// Shows it, the plate and the room around it; the pointer passes.
    visual: Cell<Option<HWND>>,
    /// Over the plate, showing nothing: takes the pointer.
    input: Cell<Option<HWND>>,
    // Kept alive with the window; its root, `scaled`, holds `host`.
    _target: DesktopWindowTarget,
    /// Scaled to its monitor's DIPs.
    scaled: ContainerVisual,
    /// In the window's DIPs: what it shows goes in it.
    host: ContainerVisual,
    /// The plate's frame in the window, DIPs, as last placed.
    frame: Cell<Option<Rect>>,
    /// How far its plate may travel, DIPs, in its window: the window that
    /// shows it covers it too.
    reach: Cell<Option<Rect>>,
    /// The plate's top-left corner on the screen, pixels.
    corner: Cell<POINT>,
    /// The client area of the window that shows it: its top-left corner on
    /// the screen, pixels.
    shows_from: Cell<POINT>,
    /// Physical pixels a DIP on its monitor.
    scale: Cell<f32>,
    shown: Cell<bool>,
    /// When it was last raised: later ones are above in its band.
    raised: Cell<u64>,
    /// The node it shows, for UI Automation.
    part: Cell<Option<NodeId>>,
    /// Windows was asked for `WM_MOUSELEAVE`.
    tracking: Cell<bool>,
    /// It stays where it is on the screen when its window moves; this
    /// lays it out again then (see [`PopupWindow::stay`]).
    stays: RefCell<Option<Rc<dyn Fn()>>>,
}

thread_local! {
    /// This thread's popups, by each of their windows.
    static POPUPS: RefCell<HashMap<isize, Weak<PopupInner>>> = RefCell::default();
    /// How many raisings there were.
    static RAISED: Cell<u64> = const { Cell::new(0) };
}

fn key(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

fn find(hwnd: HWND) -> Option<Rc<PopupInner>> {
    POPUPS
        .try_with(|p| p.borrow().get(&key(hwnd)).and_then(Weak::upgrade))
        .ok()
        .flatten()
}

fn register_class() -> Result<()> {
    static DONE: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    DONE.get_or_init(|| {
        // SAFETY: the class lives for the whole process; its procedure is
        // a plain function.
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(popup_proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).map_err(|e| e.to_string())?,
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassExW(&class) == 0 {
                return Err(windows::core::Error::from_thread().to_string());
            }
        }
        Ok(())
    })
    .clone()
    .map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e))
}

/// A popup's window, owned by `owner`, hidden.
fn create(owner: HWND, extra: WINDOW_EX_STYLE) -> Result<HWND> {
    // SAFETY: the class is registered; the window is configured before it
    // is shown.
    unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | extra,
            CLASS,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(owner),
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )
    }
}

impl PopupWindow {
    /// A popup window of `window`, hidden until shown.
    pub fn new(window: &Window, band: Band, pass: Pass) -> Result<Self> {
        let ui = Ui::current().ok_or_else(windows::core::Error::from_thread)?;
        let owner = window.inner();
        let Some(owner_hwnd) = window.hwnd() else {
            return Err(windows::core::Error::from_thread());
        };
        register_class()?;
        let visual = create(owner_hwnd, WS_EX_LAYERED | WS_EX_TRANSPARENT)?;
        let input = match pass {
            Pass::Takes => match create(owner_hwnd, WINDOW_EX_STYLE::default()) {
                Ok(h) => Some(h),
                Err(e) => {
                    // SAFETY: made above, owned by nothing else.
                    unsafe {
                        let _ = DestroyWindow(visual);
                    }
                    return Err(e);
                }
            },
            Pass::Through => None,
        };
        let made = (|| {
            let c = ui.compositor();
            let interop: ICompositorDesktopInterop = c.cast()?;
            // SAFETY: a live window of this thread.
            let target = unsafe { interop.CreateDesktopWindowTarget(visual, true)? };
            let scaled = c.CreateContainerVisual()?;
            let host = c.CreateContainerVisual()?;
            scaled.Children()?.InsertAtTop(&host)?;
            target.SetRoot(&scaled)?;
            Ok::<_, windows::core::Error>((target, scaled, host))
        })();
        let (target, scaled, host) = match made {
            Ok(m) => m,
            Err(e) => {
                // SAFETY: made above, owned by nothing else.
                unsafe {
                    let _ = DestroyWindow(visual);
                    if let Some(i) = input {
                        let _ = DestroyWindow(i);
                    }
                }
                return Err(e);
            }
        };
        // Its glass shows what is behind it.
        let on = BOOL::from(true);
        // SAFETY: a live window; the value lives through the call.
        let _ = unsafe {
            DwmSetWindowAttribute(
                visual,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&raw const on).cast(),
                size_of::<BOOL>() as u32,
            )
        };
        let inner = Rc::new(PopupInner {
            owner: Rc::downgrade(owner),
            band,
            visual: Cell::new(Some(visual)),
            input: Cell::new(input),
            _target: target,
            scaled,
            host,
            frame: Cell::new(None),
            reach: Cell::new(None),
            corner: Cell::new(POINT::default()),
            shows_from: Cell::new(POINT::default()),
            scale: Cell::new(window.scale()),
            shown: Cell::new(false),
            raised: Cell::new(0),
            part: Cell::new(None),
            tracking: Cell::new(false),
            stays: RefCell::default(),
        });
        POPUPS.with(|p| {
            let mut p = p.borrow_mut();
            p.insert(key(visual), Rc::downgrade(&inner));
            if let Some(i) = input {
                p.insert(key(i), Rc::downgrade(&inner));
            }
        });
        owner.add_popup(Rc::downgrade(&inner));
        Ok(Self(inner))
    }

    /// Where what it shows goes: in its window's DIPs.
    pub fn host(&self) -> &ContainerVisual {
        &self.0.host
    }

    /// It stays where it is on the screen when its window moves (the
    /// toasts, which are the work area's), instead of going with it:
    /// `f` runs then, and lays it out where it is in the window now.
    pub fn stay(&self, f: impl Fn() + 'static) {
        *self.0.stays.borrow_mut() = Some(Rc::new(f));
    }

    /// It shows `node`, shown apart (for UI Automation).
    pub fn set_part(&self, node: NodeId) {
        self.0.part.set(Some(node));
    }

    /// Puts it with its plate at `frame` (DIPs, in its window).
    pub fn place(&self, frame: Rect) -> Result<()> {
        self.0.frame.set(Some(frame));
        self.0.place()
    }

    /// Its plate may travel as far as `reach` (DIPs, in its window; none:
    /// it stays on its frame): the window that shows it covers that too,
    /// the window that takes the pointer only the plate.
    pub fn reach(&self, reach: Option<Rect>) -> Result<()> {
        self.0.reach.set(reach);
        self.0.place()
    }

    /// A frame in its window (DIPs) in the client area of the window that
    /// shows it, pixels: where a DWM thumbnail of it goes.
    pub fn in_visual(&self, r: Rect) -> Option<RECT> {
        let (left, top, w, h) = self.0.to_screen(r)?;
        let from = self.0.shows_from.get();
        let (x, y) = (left as i32 - from.x, top as i32 - from.y);
        Some(RECT {
            left: x,
            top: y,
            right: x + w as i32,
            bottom: y + h as i32,
        })
    }

    /// Shows it (without the activation) above its window's other popups
    /// of its band.
    pub fn show(&self) {
        let me = &self.0;
        let raised = RAISED.with(|r| {
            r.set(r.get() + 1);
            r.get()
        });
        me.raised.set(raised);
        if me.shown.replace(true) {
            me.restack();
            return;
        }
        for hwnd in [me.visual.get(), me.input.get()].into_iter().flatten() {
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
        me.restack();
    }

    pub fn hide(&self) {
        let me = &self.0;
        if !me.shown.replace(false) {
            return;
        }
        for hwnd in [me.input.get(), me.visual.get()].into_iter().flatten() {
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    pub fn shown(&self) -> bool {
        self.0.shown.get()
    }

    /// The window that takes the pointer (over the plate); the one that
    /// shows it for one the pointer passes through.
    pub fn hwnd(&self) -> Option<HWND> {
        self.0.input.get().or(self.0.visual.get())
    }

    /// The window that shows it: the plate and the room around it.
    pub fn visual_hwnd(&self) -> Option<HWND> {
        self.0.visual.get()
    }

    /// Leaves it out of recordings and screenshots, or not. The screen
    /// shows it either way.
    pub fn leave_out_of_captures(&self, on: bool) {
        let out = if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        for hwnd in [self.0.visual.get(), self.0.input.get()]
            .into_iter()
            .flatten()
        {
            // SAFETY: a live window of this thread.
            unsafe {
                let _ = SetWindowDisplayAffinity(hwnd, out);
            }
        }
    }

    /// The scale it is shown at: physical pixels a DIP on its monitor.
    pub fn scale(&self) -> f32 {
        self.0.scale.get()
    }
}

impl PopupInner {
    pub(crate) fn shown(&self) -> bool {
        self.shown.get()
    }

    pub(crate) fn part(&self) -> Option<NodeId> {
        self.part.get()
    }

    pub(crate) fn host(&self) -> &ContainerVisual {
        &self.host
    }

    /// The window that takes the pointer, if it does.
    pub(crate) fn input_hwnd(&self) -> Option<HWND> {
        self.input.get()
    }

    /// Its plate on the screen, pixels, while shown.
    pub(crate) fn plate(&self) -> Option<RECT> {
        let frame = self.frame.get().filter(|_| self.shown.get())?;
        let (c, s) = (self.corner.get(), self.scale.get());
        Some(RECT {
            left: c.x,
            top: c.y,
            right: c.x + (frame.w * s).ceil() as i32,
            bottom: c.y + (frame.h * s).ceil() as i32,
        })
    }

    /// A point on the screen (pixels) in its window, DIPs.
    pub(crate) fn to_window(&self, p: POINT) -> Option<(f32, f32)> {
        let frame = self.frame.get()?;
        let (c, s) = (self.corner.get(), self.scale.get());
        Some((
            frame.x + (p.x - c.x) as f32 / s,
            frame.y + (p.y - c.y) as f32 / s,
        ))
    }

    /// A frame in its window (DIPs) on the screen (pixels, whole): left,
    /// top, width, height.
    pub(crate) fn to_screen(&self, r: Rect) -> Option<(f64, f64, f64, f64)> {
        let frame = self.frame.get()?;
        let (c, s) = (self.corner.get(), f64::from(self.scale.get()));
        let x = |dips: f32| (f64::from(c.x) + f64::from(dips - frame.x) * s).round();
        let y = |dips: f32| (f64::from(c.y) + f64::from(dips - frame.y) * s).round();
        let (left, top) = (x(r.x), y(r.y));
        Some((left, top, x(r.x + r.w) - left, y(r.y + r.h) - top))
    }

    /// What lays it out again when its window moves, if it stays.
    pub(crate) fn stays(&self) -> Option<Rc<dyn Fn()>> {
        self.stays.borrow().clone()
    }

    /// Places its windows for its frame and its window's place now.
    pub(crate) fn place(&self) -> Result<()> {
        let (Some(frame), Some(owner)) = (self.frame.get(), self.owner.upgrade()) else {
            return Ok(());
        };
        let Some(origin) = owner.client_origin() else {
            return Ok(());
        };
        let os = owner.scale_now();
        let corner = POINT {
            x: origin.x + (frame.x * os).round() as i32,
            y: origin.y + (frame.y * os).round() as i32,
        };
        // SAFETY: a plain query.
        let monitor = unsafe { MonitorFromPoint(corner, MONITOR_DEFAULTTONEAREST) };
        let s = monitor_scale(monitor).map_or(os, |s| s * owner.zoom());
        self.corner.set(corner);
        self.scale.set(s);
        let (w, h) = ((frame.w * s).ceil() as i32, (frame.h * s).ceil() as i32);
        let room = (ROOM * s).ceil() as i32;
        // What it shows: the plate and where it may travel, on whole
        // pixels from the plate's corner.
        let shown = self.reach.get().map_or(frame, |r| union(frame, r));
        let from = POINT {
            x: corner.x + ((shown.x - frame.x) * s).floor() as i32 - room,
            y: corner.y + ((shown.y - frame.y) * s).floor() as i32 - room,
        };
        let to = POINT {
            x: corner.x + ((shown.x + shown.w - frame.x) * s).ceil() as i32 + room,
            y: corner.y + ((shown.y + shown.h - frame.y) * s).ceil() as i32 + room,
        };
        self.shows_from.set(from);
        self.scaled.SetScale(Vector3 { X: s, Y: s, Z: 1.0 })?;
        self.host.SetOffset(Vector3 {
            X: (corner.x - from.x) as f32 / s - frame.x,
            Y: (corner.y - from.y) as f32 / s - frame.y,
            Z: 0.0,
        })?;
        // SAFETY: plain calls on this thread's live windows.
        unsafe {
            if let Some(v) = self.visual.get() {
                SetWindowPos(
                    v,
                    None,
                    from.x,
                    from.y,
                    to.x - from.x,
                    to.y - from.y,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )?;
            }
            if let Some(i) = self.input.get() {
                SetWindowPos(
                    i,
                    None,
                    corner.x,
                    corner.y,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )?;
            }
        }
        Ok(())
    }

    /// Puts its window's shown popups in their order, each with the window
    /// that takes its pointer over the one that shows it.
    fn restack(&self) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let mut all: Vec<Rc<PopupInner>> = owner
            .popups()
            .into_iter()
            .filter(|p| p.shown.get())
            .collect();
        all.sort_by_key(|p| (p.band, p.raised.get()));
        for p in all {
            for hwnd in [p.visual.get(), p.input.get()].into_iter().flatten() {
                // SAFETY: a plain call on this thread's live window.
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    /// The pointer on its plate (`lparam`: pixels from the plate's corner).
    fn pointer(&self, hwnd: HWND, msg: u32, lparam: LPARAM) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let x = i32::from((lparam.0 & 0xFFFF) as u16 as i16);
        let y = i32::from(((lparam.0 >> 16) & 0xFFFF) as u16 as i16);
        let c = self.corner.get();
        let Some((x, y)) = self.to_window(POINT {
            x: c.x + x,
            y: c.y + y,
        }) else {
            return;
        };
        match msg {
            WM_MOUSEMOVE => {
                if !self.tracking.replace(true) {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: the structure lives through the call.
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                owner.pointer_moved(x, y);
            }
            _ => owner.pointer_button(x, y, msg == WM_LBUTTONDOWN, hwnd),
        }
    }
}

impl Drop for PopupInner {
    fn drop(&mut self) {
        let windows = [self.input.take(), self.visual.take()];
        if let Some(owner) = self.owner.upgrade() {
            if let (Some(part), Some(input)) = (self.part.get(), windows[0]) {
                owner.popup_closed(part, input);
            }
        }
        for hwnd in windows.into_iter().flatten() {
            // The thread's storage may be going already (a popup kept
            // in another thread-local).
            let _ = POPUPS.try_with(|p| p.borrow_mut().remove(&key(hwnd)));
            // SAFETY: this thread's window, destroyed once (Windows may
            // have destroyed it with its owner).
            unsafe {
                if IsWindow(Some(hwnd)).as_bool() {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }
}

/// Physical pixels a DIP on `monitor`.
fn monitor_scale(monitor: HMONITOR) -> Option<f32> {
    let (mut x, mut y) = (0u32, 0u32);
    // SAFETY: the two values are valid slots.
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) }.ok()?;
    (x > 0).then(|| x as f32 / 96.0)
}

/// `monitor`'s place and work area, pixels.
fn areas(monitor: HMONITOR) -> Option<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a valid structure with its size set.
    unsafe { GetMonitorInfoW(monitor, &mut info) }
        .as_bool()
        .then_some(info)
}

/// `monitor`'s work area, pixels.
fn work_area(monitor: HMONITOR) -> Option<RECT> {
    areas(monitor).map(|a| a.rcWork)
}

/// A monitor as a popup sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    /// Its work area's size in its own DIPs: the most a popup there takes.
    pub room: Size,
    /// Physical pixels a DIP there.
    pub scale: f32,
}

/// `handle` as a popup of `window` sees it: its DIPs are as large as the
/// window's size makes them.
fn monitor(window: &Window, handle: HMONITOR) -> Option<Monitor> {
    let scale = monitor_scale(handle)? * window.inner().zoom();
    let work = work_area(handle)?;
    Some(Monitor {
        room: Size::new(
            (work.right - work.left) as f32 / scale,
            (work.bottom - work.top) as f32 / scale,
        ),
        scale,
    })
}

/// A point of `window` (DIPs) on the screen, pixels.
fn on_screen(window: &Window, (x, y): (f32, f32)) -> Option<POINT> {
    let origin = window.inner().client_origin()?;
    let s = window.scale();
    Some(POINT {
        x: origin.x + (x * s).round() as i32,
        y: origin.y + (y * s).round() as i32,
    })
}

/// A point on the screen (pixels) in `window`, DIPs.
fn in_window(window: &Window, p: POINT) -> Option<(f32, f32)> {
    let origin = window.inner().client_origin()?;
    let s = window.scale();
    Some(((p.x - origin.x) as f32 / s, (p.y - origin.y) as f32 / s))
}

/// The monitor a popup of `window` from `anchor` opens on.
pub fn monitor_at(window: &Window, anchor: Anchor) -> Option<Monitor> {
    let p = on_screen(window, anchor.middle())?;
    // SAFETY: a plain query.
    monitor(window, unsafe {
        MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)
    })
}

/// `p`, brought onto `screen` when it is past it.
fn onto(screen: RECT, p: POINT) -> POINT {
    POINT {
        x: p.x.min(screen.right - 1).max(screen.left),
        y: p.y.min(screen.bottom - 1).max(screen.top),
    }
}

/// The monitor most of `window` is on.
pub fn monitor_of(window: &Window) -> Option<Monitor> {
    let hwnd = window.hwnd()?;
    // SAFETY: a plain query on a live window.
    monitor(window, unsafe {
        MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
    })
}

/// What a popup opens from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// Under an element (a menu button, a select), its start edge at the
    /// element's; over it when there is no room under it.
    Below(Rect),
    /// Beside an item (a submenu), its top a gap over the item's: after it
    /// the way the text reads, before it when there is no room.
    Beside(Rect),
    /// At a point (a context menu): its top corner where lines start
    /// there; flipped where there is no room.
    At((f32, f32)),
    /// Under an element, in its middle (a tooltip); over it when there is
    /// no room under it.
    Centred(Rect),
}

impl Anchor {
    /// The point it opens from, in the window (DIPs).
    pub fn point(self, gap: f32, rtl: bool) -> (f32, f32) {
        match self {
            Self::Below(a) => (if rtl { a.x + a.w } else { a.x }, a.y + a.h + gap),
            Self::Beside(a) => (if rtl { a.x } else { a.x + a.w }, a.y - gap),
            Self::At(p) => p,
            Self::Centred(a) => (a.x + a.w / 2.0, a.y + a.h + gap),
        }
    }

    /// What says which monitor it opens on: its element's middle.
    fn middle(self) -> (f32, f32) {
        match self {
            Self::Below(a) | Self::Beside(a) | Self::Centred(a) => {
                (a.x + a.w / 2.0, a.y + a.h / 2.0)
            }
            Self::At(p) => p,
        }
    }
}

/// Where a popup goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Its plate's frame in the window, DIPs.
    pub frame: Rect,
    /// It went the other way: over the element, before the item, or over
    /// or before the point.
    pub flipped: bool,
}

/// Where a popup's plate `size` DIPs big goes from `anchor`, `gap` DIPs
/// from an element (see the module), in `window`.
pub fn place(window: &Window, anchor: Anchor, size: Size, gap: f32, rtl: bool) -> Option<Placed> {
    let mut point = on_screen(window, anchor.point(gap, rtl))?;
    let middle = on_screen(window, anchor.middle())?;
    // SAFETY: plain queries.
    let handle = unsafe {
        let on = MonitorFromPoint(middle, MONITOR_DEFAULTTONULL);
        if on.is_invalid() {
            MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST)
        } else {
            // Windows opens it on the monitor of the point it is given.
            point = onto(areas(on)?.rcMonitor, point);
            on
        }
    };
    let rect = |r: Rect| -> Option<RECT> {
        let a = on_screen(window, (r.x, r.y))?;
        let b = on_screen(window, (r.x + r.w, r.y + r.h))?;
        Some(RECT {
            left: a.x,
            top: a.y,
            right: b.x,
            bottom: b.y,
        })
    };
    let (exclude, first) = match anchor {
        // The gap above the element too: flipped, it is a gap over it.
        Anchor::Below(a) | Anchor::Centred(a) => (
            Some(rect(Rect::new(a.x, a.y - gap, a.w, a.h + 2.0 * gap))?),
            TPM_VERTICAL,
        ),
        Anchor::Beside(a) => (Some(rect(a)?), TPM_HORIZONTAL),
        Anchor::At(_) => (None, TPM_VERTICAL),
    };
    let along = match anchor {
        Anchor::Centred(_) => TPM_CENTERALIGN,
        _ if rtl => TPM_RIGHTALIGN,
        _ => TPM_LEFTALIGN,
    };
    let scale = monitor_scale(handle)? * window.inner().zoom();
    let wanted = SIZE {
        cx: (size.w * scale).ceil() as i32,
        cy: (size.h * scale).ceil() as i32,
    };
    let flags: TRACK_POPUP_MENU_FLAGS = first | TPM_WORKAREA | TPM_TOPALIGN | along;
    let mut out = RECT::default();
    // SAFETY: every pointer is to a value that lives through the call.
    unsafe {
        CalculatePopupWindowPosition(
            &point,
            &wanted,
            flags.0,
            exclude.as_ref().map(|r| r as *const RECT),
            &mut out,
        )
    }
    .ok()?;
    if matches!(anchor, Anchor::At(_)) && out.top < point.y {
        // With no room under the point, Windows' own context menu goes
        // over it, its foot at the point (measured: `TrackPopupMenuEx`);
        // along the line it only moves back inside, as here.
        let h = out.bottom - out.top;
        let top = work_area(handle).map_or(i32::MIN, |w| w.top);
        if point.y - h >= top {
            out.top = point.y - h;
            out.bottom = point.y;
        }
    }
    let (x, y) = in_window(
        window,
        POINT {
            x: out.left,
            y: out.top,
        },
    )?;
    let flipped = match anchor {
        Anchor::Below(_) | Anchor::At(_) | Anchor::Centred(_) => out.top < point.y,
        Anchor::Beside(_) if rtl => out.left >= point.x,
        Anchor::Beside(_) => out.right <= point.x,
    };
    Some(Placed {
        frame: Rect::new(x, y, size.w, size.h),
        flipped,
    })
}

/// Where a plate `size` DIPs big goes at the end of the foot of the work
/// area of the monitor most of `window` is on, `margin` DIPs in from its
/// edges (the toasts, `02` §9): its frame in the window, DIPs.
pub fn corner(window: &Window, size: Size, margin: f32, rtl: bool) -> Option<Rect> {
    let hwnd = window.hwnd()?;
    // SAFETY: a plain query on a live window.
    let handle = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let (work, s) = (
        work_area(handle)?,
        monitor_scale(handle)? * window.inner().zoom(),
    );
    let (w, h) = ((size.w * s).ceil() as i32, (size.h * s).ceil() as i32);
    let m = (margin * s).round() as i32;
    let left = if rtl {
        work.left + m
    } else {
        work.right - m - w
    };
    let (x, y) = in_window(
        window,
        POINT {
            x: left,
            y: work.bottom - m - h,
        },
    )?;
    Some(Rect::new(x, y, size.w, size.h))
}

unsafe extern "system" fn popup_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // No GDI: the visuals cover it.
        WM_ERASEBKGND => return LRESULT(1),
        // A press does not take the activation from its window.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        // Its window places it at its monitor's scale.
        WM_DPICHANGED => return LRESULT(0),
        // The window that takes the pointer is the part's root; the one
        // that shows it is Windows' own, empty (else UI Automation, which
        // puts both under their owner, would read the part twice).
        WM_GETOBJECT => {
            if let Some(p) = find(hwnd).filter(|p| p.input.get() == Some(hwnd)) {
                if let (Some(owner), Some(part)) = (p.owner.upgrade(), p.part.get()) {
                    if let Some(r) = owner.answer_popup(part, hwnd, wparam, lparam) {
                        return r;
                    }
                }
            }
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            if let Some(p) = find(hwnd) {
                p.pointer(hwnd, msg, lparam);
                return LRESULT(0);
            }
        }
        WM_MOUSELEAVE => {
            if let Some(p) = find(hwnd) {
                p.tracking.set(false);
                if let Some(owner) = p.owner.upgrade() {
                    owner.pointer_left();
                }
                return LRESULT(0);
            }
        }
        WM_CAPTURECHANGED if lparam.0 != hwnd.0 as isize => {
            if let Some(owner) = find(hwnd).and_then(|p| p.owner.upgrade()) {
                owner.popup_capture_lost(hwnd);
            }
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            if let Some(owner) = find(hwnd).and_then(|p| p.owner.upgrade()) {
                if owner.wheel_from(wparam, lparam, msg == WM_MOUSEHWHEEL) {
                    return LRESULT(0);
                }
            }
        }
        WM_CONTEXTMENU => {
            if let Some(owner) = find(hwnd).and_then(|p| p.owner.upgrade()) {
                owner.context_menu_from(lparam);
                return LRESULT(0);
            }
        }
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            if let Some(owner) = find(hwnd).and_then(|p| p.owner.upgrade()) {
                owner.cursor_now();
                return LRESULT(1);
            }
        }
        WM_DESTROY => {
            if let Some(p) = find(hwnd) {
                if p.input.get() == Some(hwnd) {
                    if let (Some(owner), Some(part)) = (p.owner.upgrade(), p.part.get()) {
                        owner.popup_closed(part, hwnd);
                    }
                    p.input.set(None);
                }
                if p.visual.get() == Some(hwnd) {
                    p.visual.set(None);
                }
                p.shown.set(false);
            }
            // The thread may be ending, and its popups with it.
            let _ = POPUPS.try_with(|p| p.borrow_mut().remove(&key(hwnd)));
        }
        _ => {}
    }
    // SAFETY: default handling for this thread's window.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
