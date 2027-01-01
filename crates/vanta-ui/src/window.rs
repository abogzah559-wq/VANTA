//! Top-level windows that show a composition visual tree.
//!
//! Every window is made with `WS_EX_NOREDIRECTIONBITMAP`: it has no GDI
//! surface, only the visuals of its `DesktopWindowTarget`. The root visual
//! is scaled by the window's DPI, so everything under it is placed in
//! device-independent pixels (DIPs); a new monitor scale (`WM_DPICHANGED`)
//! changes that scale and lays the window out again. A resume from sleep
//! and a display change check the graphics device.
//!
//! The window feeds what the mouse, the wheel and the keyboard do to its
//! [`Input`] (see [`crate::input`]) and does what it asks: it keeps the
//! pointer while a node is pressed, sets the pointer's shape, turns the
//! IME on only while a node that takes text has the focus, and draws the
//! focus ring and the access keys over the content.
//!
//! A window may draw its own title bar ([`WindowOptions::title_bar`],
//! [`Window::set_title_bar`]): Windows' caption goes and the client area
//! reaches the window's top (`WM_NCCALCSIZE`; maximized, it stops at the
//! screen's edge). In the bar's band the window tells Windows what is
//! under the pointer (`WM_NCHITTEST`): a caption button where a node is
//! one ([`Interactive::caption`], so Windows 11 shows its snap layouts over
//! the maximize button), the client where another node takes input, and
//! the caption (moved, double-clicked, its menu) elsewhere; along its top
//! edge, unless maximized, the frame that resizes it. The pointer over a
//! caption button comes as Windows' non-client messages and goes to the
//! [`Input`] as any other; [`Window::caption`] does what Windows' own
//! button would. [`Event::Frame`] says when it is maximized or restored,
//! or becomes active or inactive.
//!
//! `#![allow(unsafe_code)]`: window creation and the window procedure are
//! Win32 calls with no safe wrapper.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::OnceLock;

use windows::core::{w, Interface, Result, BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Globalization::{
    GetLocaleInfoEx, GetUserDefaultUILanguage, LCIDToLocaleName, LOCALE_IREADINGLAYOUT,
    LOCALE_RETURN_NUMBER,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_USE_HOSTBACKDROPBRUSH,
    DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CombineRgn, CreateRectRgn, DeleteObject, GetMonitorInfoW, MonitorFromWindow,
    ScreenToClient, SetWindowRgn, MONITORINFO, MONITOR_DEFAULTTONEAREST, RGN_OR,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, GetSystemMetricsForDpi,
};
use windows::Win32::UI::Input::Ime::{
    ImmAssociateContextEx, ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME,
    ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow, CANDIDATEFORM, CFS_EXCLUDE,
    CFS_POINT, COMPOSITIONFORM, CPS_CANCEL, GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, HIMC,
    IACE_DEFAULT, IME_COMPOSITION_STRING, ISC_SHOWUICOMPOSITIONWINDOW, NI_COMPOSITIONSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetDoubleClickTime, GetKeyState, IsWindowEnabled, ReleaseCapture, SetCapture,
    TrackMouseEvent, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, VIRTUAL_KEY, VK_CONTROL, VK_DOWN,
    VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnableMenuItem, EnumWindows, GetClientRect,
    GetCursorPos, GetForegroundWindow, GetMessageTime, GetShellWindow, GetSystemMenu,
    GetWindowLongW, GetWindowPlacement, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, IsZoomed, LoadCursorW, LoadIconW, PostMessageW, RegisterClassExW,
    SetCursor, SetForegroundWindow, SetWindowLongW, SetWindowPlacement, SetWindowPos,
    SetWindowTextW, ShowWindow, SystemParametersInfoW, TrackPopupMenu, WindowFromPoint,
    CW_USEDEFAULT, GWL_EXSTYLE, GWL_STYLE, HTBORDER, HTCAPTION, HTCLIENT, HTCLOSE, HTMAXBUTTON,
    HTMINBUTTON, HTSIZEFIRST, HTSIZELAST, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_CROSS,
    IDC_HAND, IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE,
    MF_ENABLED, MF_GRAYED, MINMAXINFO, NCCALCSIZE_PARAMS, PBT_APMRESUMEAUTOMATIC,
    PBT_APMRESUMESUSPEND, SC_CLOSE, SC_KEYMENU, SC_MAXIMIZE, SC_MINIMIZE, SC_MOVE, SC_RESTORE,
    SC_SIZE, SIZE_MAXIMIZED, SIZE_MINIMIZED, SM_CXDOUBLECLK, SM_CXDRAG, SM_CXPADDEDBORDER,
    SM_CYDOUBLECLK, SM_CYDRAG, SM_CYFRAME, SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_RESTORE,
    SW_SHOW, SW_SHOWNOACTIVATE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, TPM_LAYOUTRTL, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_RIGHTALIGN, TPM_TOPALIGN, WHEEL_DELTA, WINDOWPLACEMENT, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DWMCOMPOSITIONCHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO,
    WM_GETOBJECT, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_MOVE, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSEMOVE, WM_NCRBUTTONUP,
    WM_POWERBROADCAST, WM_SETCURSOR, WM_SETFOCUS, WM_SETTINGCHANGE, WM_SHOWWINDOW, WM_SIZE,
    WM_SYSCHAR, WM_SYSCOLORCHANGE, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW,
    WPF_ASYNCWINDOWPLACEMENT, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_MAXIMIZEBOX, WS_OVERLAPPEDWINDOW,
    WS_POPUP,
};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionColorBrush, ContainerVisual, SpriteVisual};
use windows_numerics::{Vector2, Vector3};

use crate::access::provider::{Hub, WM_ACCESS_ACT, WM_ACCESS_CHANGED};
use crate::access::Snapshot;
use crate::glass::{veil, Backdrop, Kind, Material, Plate, State};
#[cfg(doc)]
use crate::input::Interactive;
use crate::input::{Caption, Chord, Cursor, Event, Input, Key, Map, Mods, Settings};
use crate::layout::{NodeId, Rect, Tree};
use crate::overlay::Overlay;
use crate::popup::PopupInner;
use crate::surface::ui_color;
use crate::tokens::{accent_seen, title_bar, Theme, BG_BASE};
use crate::ui::{tell, Ui};

const CLASS: PCWSTR = w!("vanta-ui.window");
/// How a window is made.
#[derive(Clone, Debug)]
pub struct WindowOptions<'a> {
    pub title: &'a str,
    /// The client area, DIPs.
    pub size: (f32, f32),
    /// The window's top-left corner in physical pixels; where Windows puts
    /// new windows when none (one of a fixed size: the middle of the
    /// screen), all of it on the screen, smaller where the screen is.
    pub position: Option<(i32, i32)>,
    /// Shown without taking the focus and without a taskbar button.
    pub quiet: bool,
    pub theme: Theme,
    /// It draws its own title bar, this many DIPs high (see the module);
    /// none: Windows' own.
    pub title_bar: Option<f32>,
    /// Always of this size: its edges do not take hold of the pointer, and
    /// it is neither maximized nor put beside another.
    pub fixed: bool,
    /// A scale of its own, physical pixels a DIP, whatever its monitor's,
    /// and kept when Windows changes that (render tests: no Windows
    /// setting is under 100 %). None: its monitor's.
    pub scale: Option<f32>,
    /// Made without showing: it shows when [`Window::show`] is called. Its
    /// popups show whether it does or not (a tray icon's window never
    /// does).
    pub hidden: bool,
}

impl Default for WindowOptions<'_> {
    fn default() -> Self {
        Self {
            title: "",
            size: (640.0, 420.0),
            position: None,
            quiet: false,
            theme: Theme::Dark,
            title_bar: None,
            fixed: false,
            scale: None,
            hidden: false,
        }
    }
}

/// A top-level window; closed when the last handle is dropped.
#[derive(Clone)]
pub struct Window(Rc<WindowInner>);

/// A handle to a window that does not keep it (see [`Window::downgrade`]).
#[derive(Clone)]
pub struct WeakWindow(Weak<WindowInner>);

impl WeakWindow {
    /// The window, while a handle keeps it.
    pub fn upgrade(&self) -> Option<Window> {
        self.0.upgrade().map(Window)
    }
}

pub(crate) struct WindowInner {
    hwnd: Cell<Option<HWND>>,
    // Kept alive with the window; its root, `scaled`, holds everything
    // shown.
    _target: DesktopWindowTarget,
    /// Scaled to DIPs: the background, the content, the overlay.
    scaled: ContainerVisual,
    content: ContainerVisual,
    background: SpriteVisual,
    overlay: Overlay,
    theme: Cell<Theme>,
    /// Physical pixels per DIP.
    scale: Cell<f32>,
    /// The client area, DIPs.
    size: Cell<(f32, f32)>,
    layout: RefCell<Option<Layout>>,
    closed: RefCell<Option<Rc<dyn Fn()>>>,
    /// Shown and not minimized, as Windows last said.
    seen: Cell<bool>,
    on_seen: RefCell<Option<Seen>>,
    /// Asked when the user closes it: false keeps it (the app hides it).
    closing: RefCell<Option<Rc<dyn Fn() -> bool>>>,
    /// The smallest client area the user may size it to, DIPs.
    min_size: Cell<Option<(f32, f32)>>,
    /// [`WindowOptions::fixed`].
    fixed: bool,
    input: RefCell<Input>,
    handler: RefCell<Option<Handler>>,
    /// Windows was asked for `WM_MOUSELEAVE`.
    tracking: Cell<bool>,
    /// The first half of a character typed outside the BMP.
    high: Cell<Option<u16>>,
    /// The IME is on: a node that takes text has the focus.
    ime: Cell<bool>,
    /// The window's glass shows what is behind the window.
    host_backdrop: Cell<bool>,
    /// Its background, when that is glass ([`Window::set_glass`]).
    glass: RefCell<Option<Plate>>,
    /// It hears when Windows' transparency goes or comes back.
    glass_heard: Cell<bool>,
    /// The focused node's caret, DIPs, for the IME's windows.
    caret: Cell<Option<Rect>>,
    /// The height of the title bar it draws, DIPs.
    title_bar: Cell<Option<f32>>,
    /// Its scale when it keeps one of its own ([`WindowOptions::scale`]).
    fixed_scale: Option<f32>,
    /// The user's size it is drawn at, times its monitor's scale
    /// ([`Ui::set_zoom`]); none: it does not follow it.
    zoom: Cell<Option<f32>>,
    /// The screen had no room for it at that size.
    cut: Cell<Option<Cut>>,
    /// Windows was asked for `WM_NCMOUSELEAVE`.
    tracking_caption: Cell<bool>,
    /// As [`Event::Frame`] last said.
    maximized: Cell<bool>,
    active: Cell<bool>,
    /// What its widgets are to UI Automation, once the app says (see
    /// [`Window::set_access`]).
    access: RefCell<Option<Rc<Hub>>>,
    /// Handing the app events (how deep): UI Automation's actions wait.
    delivering: Cell<u32>,
    /// Its popups' windows ([`crate::popup::PopupWindow`]).
    popups: RefCell<Vec<Weak<PopupInner>>>,
    /// The popup window the pointer was last pressed on: it keeps the
    /// pointer while a node is pressed. None: this window.
    capture_to: Cell<Option<HWND>>,
    /// The window that keeps the pointer because a node is pressed. Windows
    /// keeps it too while this window is dragged or resized by its frame:
    /// that is not ours to give back.
    held: Cell<Option<HWND>>,
    /// Told of a message of the app's own (see [`Window::on_message`]).
    hooks: RefCell<Vec<(u32, Hook)>>,
    /// Its root visual is as large as its client area, in DIPs
    /// ([`Window::overlay`]): its children may place themselves by it.
    fills: Cell<bool>,
    /// The parts of it that are there ([`Window::show_parts`]), and what is
    /// left of it for now ([`Window::leave_only`]).
    parts: RefCell<Option<Vec<RECT>>>,
    left: Cell<Option<RECT>>,
}

/// Told of a window message (its `wParam` and `lParam`).
type Hook = Rc<dyn Fn(usize, isize)>;

/// Called with each input event.
type Handler = Rc<dyn Fn(&Window, &Event)>;

/// Lays a window out (see [`Window::set_layout`]).
type Layout = Rc<dyn Fn(&Window)>;

/// Told when the window comes into view or goes out of it (see
/// [`Window::on_seen`]).
type Seen = Rc<dyn Fn(bool)>;

fn key(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

/// Windows' own words (the user's display language) read right to left.
fn windows_reads_rtl() -> bool {
    // SAFETY: the buffers live through the calls, which write within them.
    unsafe {
        let mut name = [0u16; 85];
        if LCIDToLocaleName(u32::from(GetUserDefaultUILanguage()), Some(&mut name), 0) == 0 {
            return false;
        }
        // A number, in the two halves of a DWORD.
        let mut layout = [0u16; 2];
        GetLocaleInfoEx(
            PCWSTR(name.as_ptr()),
            LOCALE_IREADINGLAYOUT | LOCALE_RETURN_NUMBER,
            Some(&mut layout),
        ) != 0
            && layout == [1, 0]
    }
}

/// Asks DWM to give the window's host backdrop brushes what is behind it,
/// which Windows 11 does only for windows that ask (ported from Muelle's
/// `gfx/backdrop.rs`). Windows 10 does not know the attribute and gives it
/// to every window.
fn ask_host_backdrop(hwnd: HWND) {
    let on = BOOL::from(true);
    // SAFETY: a live window; the attribute value lives through the call.
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            (&raw const on).cast(),
            size_of::<BOOL>() as u32,
        )
    };
}

/// A window the screen has no room for: its size there (pixels), and the
/// client's it was meant to have (DIPs).
#[derive(Clone, Copy)]
struct Cut {
    size: (i32, i32),
    meant: (f32, f32),
}

/// Whether glass is drawn as glass now (see [`crate::glass::State`]).
fn glass_drawn() -> bool {
    Ui::current()
        .and_then(|ui| ui.glass_made())
        .is_some_and(|g| g.state() == State::Glass)
}

/// Glass follows Windows: transparency, energy saver, a remote session,
/// high contrast.
fn refresh_glass() {
    if let Some(ui) = Ui::current() {
        if let Some(glass) = ui.glass_made() {
            glass.refresh(&ui);
        }
    }
}

/// A dark title bar and frame for the dark theme. Windows 10 before 20H1
/// does not know the attribute; the frame then stays light.
fn dark_frame(hwnd: HWND, theme: Theme) {
    let dark = BOOL::from(theme == Theme::Dark);
    // SAFETY: a live window; the attribute value lives through the call.
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of::<BOOL>() as u32,
        )
    };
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
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                // The app's own icon, the one its build embeds (resource 1),
                // on its caption, in Alt+Tab and on the taskbar; without one,
                // Windows' blank one.
                hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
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

impl Window {
    /// Makes and shows a window on the UI thread.
    pub fn new(ui: &Ui, options: &WindowOptions) -> Result<Self> {
        register_class()?;
        let mut ex = WS_EX_NOREDIRECTIONBITMAP;
        if options.quiet {
            ex |= WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        }
        let (x, y) = options.position.unwrap_or((CW_USEDEFAULT, CW_USEDEFAULT));
        let title = HSTRING::from(crate::text::window_title(options.title));
        // One of a fixed size keeps its edge, which gives it its shadow and
        // corners; what the edge does goes (`WindowInner::fixed`).
        let style = if options.fixed {
            WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 & !WS_MAXIMIZEBOX.0)
        } else {
            WS_OVERLAPPEDWINDOW
        };
        // SAFETY: the class is registered and every pointer outlives the
        // call; the size is set once the window's DPI is known.
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                CLASS,
                &title,
                style,
                x,
                y,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?
        };
        let made = Self::compose(ui, hwnd, options, Some(ui.zoom()));
        if made.is_err() {
            // SAFETY: the window was made above and nothing else owns it.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
        made
    }

    /// A bar along an edge of a screen at `rect` (physical pixels): no
    /// frame, above other windows, never activated and without a taskbar
    /// button, and no background: what it shows is all there is of it
    /// (its glass, which may leave room round rounded ends or between
    /// islands). Made hidden: [`Window::show`] shows it.
    pub fn bar(ui: &Ui, rect: RECT, theme: Theme) -> Result<Self> {
        Self::on_top(ui, rect, theme, WINDOW_EX_STYLE::default(), None)
    }

    /// A [`Window::bar`] with `more` styles, at `scale` (none: its
    /// monitor's).
    fn on_top(
        ui: &Ui,
        rect: RECT,
        theme: Theme,
        more: WINDOW_EX_STYLE,
        scale: Option<f32>,
    ) -> Result<Self> {
        register_class()?;
        let ex =
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | more;
        // SAFETY: the class is registered and every pointer outlives the
        // call.
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                CLASS,
                &HSTRING::new(),
                WS_POPUP,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?
        };
        // SAFETY: a plain query on the window made above.
        let monitor = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        let fixed = scale;
        let scale = fixed.unwrap_or(monitor);
        let options = WindowOptions {
            size: (
                (rect.right - rect.left) as f32 / scale,
                (rect.bottom - rect.top) as f32 / scale,
            ),
            position: Some((rect.left, rect.top)),
            quiet: true,
            theme,
            hidden: true,
            scale: fixed,
            ..WindowOptions::default()
        };
        let made = Self::compose(ui, hwnd, &options, None);
        match made {
            Ok(window) => {
                window.0.background.SetIsVisible(false)?;
                window.set_bounds(rect);
                Ok(window)
            }
            Err(e) => {
                // SAFETY: the window was made above and nothing else owns it.
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                Err(e)
            }
        }
    }

    /// A performance overlay's window at `rect` (physical pixels, `04`
    /// S5.1): a [`Window::bar`] that the pointer passes through
    /// (`WS_EX_LAYERED | WS_EX_TRANSPARENT`, without layered attributes:
    /// its visuals are all there is of it). Its root visual is as large as
    /// its client area (in DIPs), sized by the compositor in the same frame
    /// as the window: a child placed by
    /// `RelativeOffsetAdjustment` stays where it is on the screen while
    /// the window grows or shrinks round it. `scale` (physical pixels a
    /// DIP) is its own, kept whatever its monitor's: the overlay's own size
    /// times the screen's. Made hidden.
    pub fn overlay(ui: &Ui, rect: RECT, theme: Theme, scale: f32) -> Result<Self> {
        let window = Self::on_top(
            ui,
            rect,
            theme,
            WS_EX_LAYERED | WS_EX_TRANSPARENT,
            Some(scale),
        )?;
        window.0.fills.set(true);
        window.0.fill()?;
        Ok(window)
    }

    /// An island's panel at `rect` (physical pixels, `04` S4): a
    /// [`Window::bar`] at `scale` (physical pixels a DIP, its own), whose
    /// root is as large as the window in the compositor's frame, as an
    /// [`Window::overlay`]'s, but which takes the pointer. Made hidden.
    pub fn island(ui: &Ui, rect: RECT, theme: Theme, scale: f32) -> Result<Self> {
        let window = Self::on_top(ui, rect, theme, WINDOW_EX_STYLE::default(), Some(scale))?;
        window.0.fills.set(true);
        window.0.fill()?;
        Ok(window)
    }

    /// Lets the pointer through an [`Window::overlay`] to what is under
    /// it (`true`, as it is made) or has the window take it: its
    /// `WS_EX_TRANSPARENT`, which a layered window's hit test follows. It
    /// stays layered, so what it shows does not change.
    pub fn set_click_through(&self, through: bool) {
        let Some(hwnd) = self.hwnd() else {
            return;
        };
        let bit = WS_EX_TRANSPARENT.0;
        // SAFETY: a window of this thread; only one bit of its extended
        // style changes.
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let to = if through { ex | bit } else { ex & !bit };
            if to != ex {
                SetWindowLongW(hwnd, GWL_EXSTYLE, to as i32);
            }
        }
    }

    /// Whether the pointer goes through the window ([`Window::set_click_through`]).
    pub fn click_through(&self) -> bool {
        let Some(hwnd) = self.hwnd() else {
            return false;
        };
        // SAFETY: a plain query on a window of this thread.
        let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        ex & WS_EX_TRANSPARENT.0 != 0
    }

    /// `zoom`: the user's size, when the window follows it.
    fn compose(ui: &Ui, hwnd: HWND, options: &WindowOptions, zoom: Option<f32>) -> Result<Self> {
        let compositor = ui.compositor();
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        // SAFETY: `hwnd` is a live window of this thread.
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, true)? };
        let scaled = compositor.CreateContainerVisual()?;
        let background = compositor.CreateSpriteVisual()?;
        background.SetBrush(
            &compositor.CreateColorBrushWithColor(ui_color(BG_BASE.get(options.theme)))?,
        )?;
        scaled.Children()?.InsertAtBottom(&background)?;
        let content = compositor.CreateContainerVisual()?;
        scaled.Children()?.InsertAtTop(&content)?;
        let overlay = Overlay::new(ui, &scaled)?;
        target.SetRoot(&scaled)?;
        let inner = Rc::new(WindowInner {
            hwnd: Cell::new(Some(hwnd)),
            _target: target,
            scaled,
            content,
            background,
            overlay,
            theme: Cell::new(options.theme),
            scale: Cell::new(1.0),
            size: Cell::new(options.size),
            layout: RefCell::new(None),
            closed: RefCell::new(None),
            seen: Cell::new(false),
            on_seen: RefCell::new(None),
            closing: RefCell::new(None),
            min_size: Cell::new(options.fixed.then_some(options.size)),
            fixed: options.fixed,
            input: RefCell::new(Input::default()),
            handler: RefCell::new(None),
            tracking: Cell::new(false),
            high: Cell::new(None),
            ime: Cell::new(false),
            host_backdrop: Cell::new(false),
            glass: RefCell::default(),
            glass_heard: Cell::new(false),
            caret: Cell::new(None),
            title_bar: Cell::new(options.title_bar),
            fixed_scale: options.scale,
            zoom: Cell::new(zoom.filter(|_| options.scale.is_none())),
            cut: Cell::new(None),
            tracking_caption: Cell::new(false),
            maximized: Cell::new(false),
            active: Cell::new(false),
            access: RefCell::new(None),
            delivering: Cell::new(0),
            popups: RefCell::default(),
            capture_to: Cell::new(None),
            held: Cell::new(None),
            hooks: RefCell::default(),
            fills: Cell::new(false),
            parts: RefCell::default(),
            left: Cell::new(None),
        });
        ui.windows
            .borrow_mut()
            .insert(key(hwnd), Rc::downgrade(&inner));
        // SAFETY: plain calls on the live window; the rectangle lives
        // through the call.
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            inner.set_scale(options.scale.unwrap_or(dpi as f32 / 96.0 * inner.zoom()))?;
            dark_frame(hwnd, options.theme);
            // No node takes text yet.
            ime_on(hwnd, false);
            let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
            let ex = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
            let scale = inner.scale.get();
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: (options.size.0 * scale).round() as i32,
                bottom: (options.size.1 * scale).round() as i32,
            };
            AdjustWindowRectExForDpi(&mut rect, style, false, ex, dpi)?;
            let mut flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
            if options.title_bar.is_some() {
                // No caption: the client area reaches the window's top.
                rect.top = 0;
                flags |= SWP_FRAMECHANGED;
            }
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                rect.right - rect.left,
                rect.bottom - rect.top,
                flags,
            )?;
            if options.position.is_none() {
                let mut at = RECT::default();
                GetWindowRect(hwnd, &mut at)?;
                if let Some(area) = work_area(hwnd) {
                    let to = within(if options.fixed { middle(at, area) } else { at }, area);
                    if to != at {
                        SetWindowPos(
                            hwnd,
                            None,
                            to.left,
                            to.top,
                            to.right - to.left,
                            to.bottom - to.top,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        )?;
                    }
                }
            }
            inner.client_resized();
            if !options.hidden {
                let _ = ShowWindow(
                    hwnd,
                    if options.quiet {
                        SW_SHOWNOACTIVATE
                    } else {
                        SW_SHOW
                    },
                );
            }
        }
        Ok(Self(inner))
    }

    pub fn hwnd(&self) -> Option<HWND> {
        self.0.hwnd.get()
    }

    pub(crate) fn inner(&self) -> &Rc<WindowInner> {
        &self.0
    }

    /// Draws its own title bar `height` DIPs high, or Windows' own (none).
    /// The window keeps its frame on the screen; its client area grows or
    /// shrinks by Windows' caption.
    pub fn set_title_bar(&self, height: Option<f32>) -> Result<()> {
        let before = self.0.title_bar.replace(height);
        if before.is_some() == height.is_some() {
            return Ok(());
        }
        if let Some(hwnd) = self.hwnd() {
            // SAFETY: plain call on the live window; it asks for the frame
            // again (`WM_NCCALCSIZE`) and sends `WM_SIZE`.
            unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )?;
            }
            self.0.client_resized();
        }
        Ok(())
    }

    /// The height of the title bar it draws, DIPs.
    pub fn title_bar(&self) -> Option<f32> {
        self.0.title_bar.get()
    }

    /// Does what Windows' caption button `which` does: minimizes,
    /// maximizes or restores, or closes (`WM_SYSCOMMAND`, after the input
    /// being handled).
    pub fn caption(&self, which: Caption) {
        let Some(hwnd) = self.hwnd() else {
            return;
        };
        let command = match which {
            Caption::Minimize => SC_MINIMIZE,
            Caption::Maximize if self.maximized() => SC_RESTORE,
            Caption::Maximize => SC_MAXIMIZE,
            Caption::Close => SC_CLOSE,
        };
        // SAFETY: posts to this thread's live window.
        let _ = unsafe {
            PostMessageW(
                Some(hwnd),
                WM_SYSCOMMAND,
                WPARAM(command as usize),
                LPARAM(0),
            )
        };
    }

    /// It fills the screen (maximized).
    pub fn maximized(&self) -> bool {
        // SAFETY: plain query of a window handle.
        self.hwnd()
            .is_some_and(|hwnd| unsafe { IsZoomed(hwnd) }.as_bool())
    }

    /// It is the active window, as Windows last said (`WM_ACTIVATE`).
    pub fn active(&self) -> bool {
        self.0.active.get()
    }

    /// The visual everything in the window goes under, in DIPs (below the
    /// focus ring and the access keys).
    pub fn root(&self) -> &ContainerVisual {
        &self.0.content
    }

    /// Physical pixels per DIP.
    pub fn scale(&self) -> f32 {
        self.0.scale.get()
    }

    /// The client area, DIPs.
    pub fn size(&self) -> (f32, f32) {
        self.0.size.get()
    }

    /// Lays the window out now and after every change of size or scale.
    /// `f` gets the window; it must not keep a handle to it (that would
    /// keep the window alive).
    pub fn set_layout(&self, f: impl Fn(&Window) + 'static) {
        let f: Layout = Rc::new(f);
        *self.0.layout.borrow_mut() = Some(Rc::clone(&f));
        f(self);
    }

    /// Called once when the window is gone (closed by the user or by
    /// [`Window::close`]).
    pub fn on_closed(&self, f: impl Fn() + 'static) {
        *self.0.closed.borrow_mut() = Some(Rc::new(f));
    }

    /// Called with true when it comes into view (shown, not minimized)
    /// and with false when it goes out of it (hidden, minimized, closed):
    /// what it shows that costs while it is seen (live readings) can rest
    /// meanwhile.
    pub fn on_seen(&self, f: impl Fn(bool) + 'static) {
        *self.0.on_seen.borrow_mut() = Some(Rc::new(f));
    }

    /// It is shown and not minimized.
    pub fn seen(&self) -> bool {
        self.0.seen.get()
    }

    /// Its frame and background in `theme`.
    pub fn set_theme(&self, theme: Theme) -> Result<()> {
        self.0.theme.set(theme);
        let brush: CompositionColorBrush = self.0.background.Brush()?.cast()?;
        brush.SetColor(ui_color(BG_BASE.get(theme)))?;
        if let Some(hwnd) = self.hwnd() {
            dark_frame(hwnd, theme);
        }
        let glass = self.0.glass.borrow().clone();
        if let (Some(plate), Some(ui)) = (glass, Ui::current()) {
            plate.set_theme(&ui, theme)?;
            self.0.back(true)?;
        }
        self.0.sync();
        Ok(())
    }

    /// The window's background: glass of `material` over what is behind
    /// the window, or (none, and Solid) its own colour. `bg.base` lies over
    /// the glass, strong enough for text ([`crate::glass::veil`]); with
    /// Windows' transparency off, saving power or in high contrast the
    /// window is its own colour, as Windows' own windows are.
    pub fn set_glass(&self, ui: &Ui, material: Option<Material>) -> Result<()> {
        let me = &self.0;
        let material = material.filter(|m| m.kind != Kind::Solid);
        let had = me.glass.borrow().clone();
        match (material, had) {
            (None, None) => return Ok(()),
            (None, Some(plate)) => {
                me.scaled.Children()?.Remove(plate.visual())?;
                me.glass.borrow_mut().take();
            }
            (Some(m), Some(plate)) => plate.set_material(ui, m)?,
            (Some(m), None) => {
                self.use_host_backdrop();
                let theme = me.theme.get();
                let plate = Plate::new(ui, m, Backdrop::Host, 0.0, theme, me.scale.get())?;
                plate.show_shadow(false)?;
                plate.show_frame(ui, false)?;
                let (width, height) = me.size.get();
                plate.set_size(ui, width, height)?;
                me.scaled
                    .Children()?
                    .InsertAbove(plate.visual(), &me.background)?;
                *me.glass.borrow_mut() = Some(plate);
            }
        }
        if !me.glass_heard.replace(true) {
            ui.glass()?.watch_for(me, |w| tell(w.back(false)));
        }
        me.back(true)
    }

    /// The material of the window's background, when it is glass (tests).
    pub fn glass(&self) -> Option<Material> {
        self.0.glass.borrow().as_ref().map(Plate::material)
    }

    /// Whether what is behind the window shows through it now.
    pub fn see_through(&self) -> bool {
        self.0.glass.borrow().is_some() && glass_drawn()
    }

    /// Lets glass in this window show what is behind the window
    /// ([`crate::glass::Backdrop::Host`]), for top-level glass windows;
    /// asked again when DWM restarts.
    pub fn use_host_backdrop(&self) {
        self.0.host_backdrop.set(true);
        if let Some(hwnd) = self.hwnd() {
            ask_host_backdrop(hwnd);
        }
    }

    pub fn set_title(&self, title: &str) -> Result<()> {
        match self.hwnd() {
            // SAFETY: a live window of this thread; the text lives through
            // the call.
            Some(hwnd) => unsafe {
                SetWindowTextW(hwnd, &HSTRING::from(crate::text::window_title(title)))
            },
            None => Ok(()),
        }
    }

    /// Called with each input event (see [`crate::input`]). Events that a
    /// call of the app causes ([`Window::set_targets`], [`Window::focus`])
    /// come before the call returns: the app holds no borrow across it
    /// that the handler needs.
    pub fn on_input(&self, f: impl Fn(&Window, &Event) + 'static) {
        *self.0.handler.borrow_mut() = Some(Rc::new(f));
    }

    /// The nodes that take input, after each layout:
    /// `Map::new(&tree, &interactive)`.
    pub fn set_targets(&self, map: Map) {
        let events = self.0.input.borrow_mut().set_map(map);
        self.0.deliver(events);
        self.access_changed();
    }

    /// Gives UI Automation the window's widgets (see [`crate::access`]):
    /// `source` reads them as they are now, with the roles' words in the
    /// app's language, or none while the app cannot say (it is busy: what
    /// was read last stands). Once.
    pub fn set_access(&self, source: impl Fn() -> Option<Snapshot> + 'static) {
        let Some(hwnd) = self.0.hwnd.get() else {
            return;
        };
        if self.0.access.borrow().is_some() {
            return;
        }
        let hub = Hub::new(Rc::downgrade(&self.0), hwnd, Rc::new(source));
        *self.0.access.borrow_mut() = Some(hub);
    }

    /// The widgets may have changed with nothing the window saw (no input,
    /// no layout): a timer, the app's own work. Clients listening are told
    /// what did.
    pub fn access_changed(&self) {
        self.0.access_changed();
    }

    /// Moves the focus to `node` (none: to no node); `visible` shows the
    /// focus ring (none: as it was).
    pub fn focus(&self, node: Option<NodeId>, visible: Option<bool>) {
        let events = self.0.input.borrow_mut().focus(node, visible);
        self.0.deliver(events);
    }

    /// What takes the focus for `node` of `tree`: itself, or the first node
    /// inside it that does (a row of choices takes none itself, the chosen
    /// one does).
    pub fn focusable_in(&self, tree: &Tree, node: NodeId) -> Option<NodeId> {
        self.0.focusable_nodes().into_iter().find(|&n| {
            let mut at = Some(n);
            while let Some(n) = at.filter(|&n| tree.contains(n)) {
                if n == node {
                    return true;
                }
                at = tree.parent(n);
            }
            false
        })
    }

    pub fn focused(&self) -> Option<NodeId> {
        self.0.input.borrow().focused()
    }

    /// Whether the focus shows (see [`Input::focus_shown`]): a widget that
    /// draws its own ring draws it then.
    pub fn focus_shown(&self) -> bool {
        self.0.input.borrow().focus_shown()
    }

    /// Whether the last scroll came in fractions of a wheel's notch: see
    /// [`Input::scrolled_finely`].
    pub fn scrolled_finely(&self) -> bool {
        self.0.input.borrow().scrolled_finely()
    }

    pub fn hovered(&self) -> Option<NodeId> {
        self.0.input.borrow().hovered()
    }

    /// The node that shows pressed.
    pub fn pressed(&self) -> Option<NodeId> {
        self.0.input.borrow().pressed()
    }

    /// Answers `chord` with [`Event::Shortcut`] `id`.
    pub fn add_shortcut(&self, chord: Chord, id: u32) {
        self.0.input.borrow_mut().add_shortcut(chord, id);
    }

    pub fn remove_shortcut(&self, id: u32) {
        self.0.input.borrow_mut().remove_shortcut(id);
    }

    /// Where the caret of the focused node that takes text is, DIPs: the
    /// IME puts its windows by it.
    pub fn set_caret(&self, caret: Option<Rect>) {
        self.0.caret.set(caret);
        if self.0.ime.get() {
            self.0.place_ime();
        }
    }

    /// Has the input method forget what it is composing in this window.
    pub fn drop_composition(&self) {
        self.0.drop_composition();
    }

    /// The focus ring's outer edge, DIPs, when it shows.
    pub fn ring(&self) -> Option<Rect> {
        self.0.overlay.ring_rect()
    }

    /// The access keys on show, and where, DIPs.
    pub fn access_keys(&self) -> Vec<(char, Rect)> {
        self.0.overlay.tip_rects()
    }

    pub fn close(&self) {
        if let Some(hwnd) = self.0.hwnd.get() {
            // SAFETY: the window belongs to this thread.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    /// Shows it (restored when it was minimized); `activate` brings it to
    /// the front with the focus, as a window the user asked for.
    pub fn show(&self, activate: bool) {
        let Some(hwnd) = self.0.hwnd.get() else {
            return;
        };
        // SAFETY: the window belongs to this thread.
        unsafe {
            let how = if IsIconic(hwnd).as_bool() {
                SW_RESTORE
            } else if activate {
                SW_SHOW
            } else {
                SW_SHOWNOACTIVATE
            };
            let _ = ShowWindow(hwnd, how);
            if activate {
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }

    /// Hides it; it keeps all it holds.
    pub fn hide(&self) {
        if let Some(hwnd) = self.0.hwnd.get() {
            // SAFETY: the window belongs to this thread.
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    /// It is shown (minimized included).
    pub fn visible(&self) -> bool {
        // SAFETY: a plain query.
        self.0
            .hwnd
            .get()
            .is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd) }.as_bool())
    }

    /// It is on the taskbar only.
    pub fn minimized(&self) -> bool {
        // SAFETY: a plain query.
        self.0
            .hwnd
            .get()
            .is_some_and(|hwnd| unsafe { IsIconic(hwnd) }.as_bool())
    }

    /// Makes it the foreground window, shown or not: a hidden window that
    /// owns a menu takes the keys this way and hears when the user goes
    /// elsewhere (Windows asks the same of a tray icon's menu). It gives
    /// it back with [`give_foreground_back`] once its menu closed.
    pub fn take_foreground(&self) -> bool {
        // SAFETY: plain queries.
        let front = unsafe { GetForegroundWindow() };
        if usable(front) {
            BEFORE.set(front.0 as isize);
        }
        // SAFETY: the window belongs to this thread.
        self.0
            .hwnd
            .get()
            .is_some_and(|hwnd| unsafe { SetForegroundWindow(hwnd) }.as_bool())
    }

    /// Gives the front back to the window that had it before this one took
    /// it ([`Window::take_foreground`]), while this one stays in view;
    /// nothing when the front is elsewhere already.
    pub fn give_foreground_back(&self) {
        let Some(hwnd) = self.0.hwnd.get() else {
            return;
        };
        // SAFETY: plain queries and a request.
        unsafe {
            if GetForegroundWindow() != hwnd {
                return;
            }
            let before = HWND(BEFORE.get() as *mut _);
            // A click had it in front before it asked for it: then the one
            // under it.
            let to = if before != hwnd && usable(before) {
                before
            } else {
                topmost()
            };
            let _ = SetForegroundWindow(to);
        }
    }

    /// Asked when the user closes it (the close button, Alt+F4, the
    /// window's menu): `f` returning false keeps it, and the app does what
    /// closing means to it (hides it).
    pub fn on_close(&self, f: impl Fn() -> bool + 'static) {
        *self.0.closing.borrow_mut() = Some(Rc::new(f));
    }

    /// The smallest client area the user may size it to, DIPs.
    pub fn set_min_size(&self, size: Option<(f32, f32)>) {
        self.0.min_size.set(size);
    }

    /// A point on the screen (physical pixels) in its client area, DIPs:
    /// where a popup that opens from it at a point of the screen goes (a
    /// tray icon's menu).
    pub fn from_screen(&self, x: i32, y: i32) -> Option<(f32, f32)> {
        let hwnd = self.0.hwnd.get()?;
        let mut p = POINT { x, y };
        // SAFETY: `p` lives through the call.
        unsafe { ScreenToClient(hwnd, &mut p) }.ok().ok()?;
        let scale = self.0.scale.get();
        Some((p.x as f32 / scale, p.y as f32 / scale))
    }

    /// Its top-left corner on the screen (physical pixels), as
    /// [`WindowOptions::position`] takes it; none while it is maximized or
    /// minimized (where it was before is where it goes back).
    pub fn position(&self) -> Option<(i32, i32)> {
        let hwnd = self.0.hwnd.get()?;
        let mut r = RECT::default();
        // SAFETY: plain queries of a window of this thread; `r` lives
        // through the call.
        unsafe {
            if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return None;
            }
            GetWindowRect(hwnd, &mut r).ok()?;
        }
        Some((r.left, r.top))
    }

    /// Moves its top-left corner to `(x, y)` on the screen (physical
    /// pixels), keeping its size: a hidden window that owns a tray icon's
    /// menu goes to the icon's monitor, whose scale the menu takes.
    pub fn move_to(&self, x: i32, y: i32) {
        if let Some(hwnd) = self.0.hwnd.get() {
            // SAFETY: the window belongs to this thread.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    /// A handle that does not keep the window: for what the window itself
    /// holds (its hooks).
    pub fn downgrade(&self) -> WeakWindow {
        WeakWindow(Rc::downgrade(&self.0))
    }

    /// Puts the whole window at `rect` on the screen (physical pixels): a
    /// bar on its edge.
    pub fn set_bounds(&self, rect: RECT) {
        if let Some(hwnd) = self.0.hwnd.get() {
            // SAFETY: the window belongs to this thread.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    /// Leaves only `part` of the window (pixels from its corner) shown and
    /// under the pointer; none: all of it again, or its parts.
    pub fn leave_only(&self, part: Option<RECT>) {
        self.0.left.set(part);
        self.0.cut_out();
    }

    /// Only `parts` of the window (pixels from its corner) are there: beside
    /// them nothing shows, and the pointer reaches what is under the window.
    /// None: all of it.
    pub fn show_parts(&self, parts: Option<Vec<RECT>>) {
        if *self.0.parts.borrow() != parts {
            *self.0.parts.borrow_mut() = parts;
            self.0.cut_out();
        }
    }

    /// Tells `f` of each message `msg` the window gets, with its `wParam`
    /// and `lParam`, before the window handles it as usual: a message the
    /// app asked Windows to send it (an AppBar's notifications).
    pub fn on_message(&self, msg: u32, f: impl Fn(usize, isize) + 'static) {
        self.0.hooks.borrow_mut().push((msg, Rc::new(f)));
    }
}

impl WindowInner {
    /// Gives the window the shape its parts make.
    fn cut_out(&self) {
        let Some(hwnd) = self.hwnd.get() else {
            return;
        };
        let parts = match self.left.get() {
            Some(left) => Some(vec![left]),
            None => self.parts.borrow().clone(),
        };
        // SAFETY: the window belongs to this thread; Windows owns the
        // region once it is the window's, the others go here.
        unsafe {
            let region = parts.map(|parts| {
                let all = CreateRectRgn(0, 0, 0, 0);
                for r in parts {
                    let one = CreateRectRgn(r.left, r.top, r.right, r.bottom);
                    let _ = CombineRgn(Some(all), Some(all), Some(one), RGN_OR);
                    let _ = DeleteObject(one.into());
                }
                all
            });
            let _ = SetWindowRgn(hwnd, region, false);
        }
    }

    fn set_scale(&self, scale: f32) -> Result<()> {
        self.scale.set(scale);
        self.input.borrow_mut().set_settings(settings(scale));
        self.scaled.SetScale(Vector3 {
            X: scale,
            Y: scale,
            Z: 1.0,
        })?;
        let glass = self.glass.borrow().clone();
        if let (Some(plate), Some(ui)) = (glass, Ui::current()) {
            plate.set_scale(&ui, scale)?;
        }
        self.fill()
    }

    /// The root as large as the client area: the compositor sizes it from
    /// the window's pixels, divided by its scale to DIPs.
    fn fill(&self) -> Result<()> {
        if !self.fills.get() {
            return Ok(());
        }
        let per = 1.0 / self.scale.get().max(0.01);
        self.scaled
            .SetRelativeSizeAdjustment(Vector2 { X: per, Y: per })?;
        self.content
            .SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })
    }

    /// Reads the client size and lays the window out.
    fn client_resized(self: &Rc<Self>) {
        let Some(hwnd) = self.hwnd.get() else {
            return;
        };
        let mut rect = RECT::default();
        // SAFETY: `rect` is a valid out slot.
        if unsafe { GetClientRect(hwnd, &mut rect) }.is_err() {
            return;
        }
        let scale = self.scale.get();
        let size = (
            (rect.right - rect.left) as f32 / scale,
            (rect.bottom - rect.top) as f32 / scale,
        );
        self.size.set(size);
        tell(self.background.SetSize(Vector2 {
            X: size.0,
            Y: size.1,
        }));
        let glass = self.glass.borrow().clone();
        if let (Some(plate), Some(ui)) = (glass, Ui::current()) {
            tell(plate.set_size(&ui, size.0, size.1));
        }
        let layout = self.layout.borrow().clone();
        if let Some(f) = layout {
            f(&Window(Rc::clone(self)));
        }
    }

    /// The user's size it follows, 1 for a window that follows none.
    pub(crate) fn zoom(&self) -> f32 {
        self.zoom.get().unwrap_or(1.0)
    }

    /// Drawn at `zoom` from now on: its size in DIPs stays, as far as its
    /// monitor's work area has the room.
    pub(crate) fn set_zoom(self: &Rc<Self>, zoom: f32) {
        let (Some(was), Some(hwnd)) = (self.zoom.get(), self.hwnd.get()) else {
            return;
        };
        self.zoom.set(Some(zoom));
        let grow = zoom / was;
        let scale = self.scale.get();
        tell(self.set_scale(scale * grow));
        // SAFETY: plain queries and moves of this thread's live window;
        // every out slot is valid. Sizing it sends WM_SIZE, which lays out
        // again; the explicit call below covers an unchanged size.
        unsafe {
            let mut place = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            let mut rect = RECT::default();
            let work = work_area(hwnd);
            if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                // Its size once it is restored.
                if GetWindowPlacement(hwnd, &mut place).is_ok() {
                    let r = place.rcNormalPosition;
                    let times = |a: i32, b: i32| ((b - a) as f32 * grow).round() as i32;
                    let want = (times(r.left, r.right), times(r.top, r.bottom));
                    place.rcNormalPosition = grown(r, want, work.map(at_origin));
                    place.flags = WPF_ASYNCWINDOWPLACEMENT;
                    let _ = SetWindowPlacement(hwnd, &place);
                }
            } else if GetWindowRect(hwnd, &mut rect).is_ok() {
                // What Windows draws round it keeps its size.
                let mut inner = RECT::default();
                let _ = GetClientRect(hwnd, &mut inner);
                let frame = (
                    rect.right - rect.left - inner.right,
                    rect.bottom - rect.top - inner.bottom,
                );
                // One the screen cut before is as large as it was meant to
                // be, unless the user sized it since.
                let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
                let client = match self.cut.take() {
                    Some(cut) if cut.size == (w, h) => cut.meant,
                    _ => (inner.right as f32 / scale, inner.bottom as f32 / scale),
                };
                let now = self.scale.get();
                let want = (
                    (client.0 * now).round() as i32 + frame.0,
                    (client.1 * now).round() as i32 + frame.1,
                );
                let r = grown(rect, want, work);
                let size = (r.right - r.left, r.bottom - r.top);
                self.cut.set((size != want).then_some(Cut {
                    size,
                    meant: client,
                }));
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        self.client_resized();
    }

    /// Shows its glass, or its own colour in its place; `veiled`: with
    /// `bg.base` over the glass laid again (a new material or theme).
    fn back(&self, veiled: bool) -> Result<()> {
        let glass = self.glass.borrow();
        let clear = glass.is_some() && glass_drawn();
        self.background.SetIsVisible(!clear)?;
        if let (Some(plate), Some(ui)) = (glass.as_ref(), Ui::current()) {
            plate.visual().SetIsVisible(clear)?;
            if veiled {
                let theme = self.theme.get();
                let strength = veil(&plate.material(), theme);
                let colour = BG_BASE.get(theme).with_alpha(strength);
                let brush = ui
                    .compositor()
                    .CreateColorBrushWithColor(ui_color(colour))?;
                plate.set_layers(&ui, &[brush.cast()?])?;
            }
        }
        Ok(())
    }

    fn dpi_changed(self: &Rc<Self>, dpi: u32, suggested: &RECT) {
        if self.fixed_scale.is_some() {
            return;
        }
        let Some(hwnd) = self.hwnd.get() else {
            return;
        };
        tell(self.set_scale(dpi as f32 / 96.0 * self.zoom()));
        // SAFETY: plain call on the live window. It sends WM_SIZE, which
        // lays out again; the explicit call below covers an unchanged size.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.client_resized();
    }

    /// Hands `events` to the app, after bringing Windows and the overlay
    /// in line with the input state.
    pub(crate) fn deliver(self: &Rc<Self>, events: Vec<Event>) {
        self.sync();
        if events.is_empty() {
            return;
        }
        let handler = self.handler.borrow().clone();
        if let Some(f) = handler {
            let window = Window(Rc::clone(self));
            self.delivering.set(self.delivering.get() + 1);
            for e in &events {
                f(&window, e);
            }
            self.delivering.set(self.delivering.get() - 1);
        }
        // What only moves the pointer changes nothing UI Automation reads.
        if events
            .iter()
            .any(|e| !matches!(e, Event::Hover(..) | Event::Pointer(..)))
        {
            self.access_changed();
        }
    }

    /// Whether the app is being handed an event.
    pub(crate) fn delivering(&self) -> bool {
        self.delivering.get() > 0
    }

    pub(crate) fn access_changed(&self) {
        let hub = self.access.borrow().clone();
        if let Some(hub) = hub {
            hub.changed();
        }
    }

    pub(crate) fn access_stale(&self) {
        let hub = self.access.borrow().clone();
        if let Some(hub) = hub {
            hub.stale();
        }
    }

    /// Posts the window one of its private messages; false when it could
    /// not.
    pub(crate) fn post(&self, msg: u32) -> bool {
        let Some(hwnd) = self.hwnd.get() else {
            return false;
        };
        // SAFETY: a message with no parameters to this thread's window.
        unsafe { PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0)).is_ok() }
    }

    /// The node with the focus, unless the input is being changed.
    pub(crate) fn focused_node(&self) -> Option<NodeId> {
        self.input.try_borrow().ok()?.focused()
    }

    /// The nodes that take the focus now (focusable and enabled).
    pub(crate) fn focusable_nodes(&self) -> Vec<NodeId> {
        match self.input.try_borrow() {
            Ok(input) => input
                .map()
                .targets
                .iter()
                .filter(|t| t.what.focusable && t.what.enabled)
                .map(|t| t.node)
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Moves the focus to `node`, the ring as it was (UI Automation's
    /// `SetFocus`).
    pub(crate) fn focus_node(self: &Rc<Self>, node: NodeId) {
        let events = self.input.borrow_mut().focus(Some(node), None);
        self.deliver(events);
    }

    /// Physical pixels per DIP.
    pub(crate) fn scale_now(&self) -> f32 {
        self.scale.get()
    }

    /// The client area's top-left corner on the screen, pixels.
    pub(crate) fn client_origin(&self) -> Option<POINT> {
        let hwnd = self.hwnd.get()?;
        let mut p = POINT::default();
        // SAFETY: `p` is a valid in and out slot.
        unsafe { ClientToScreen(hwnd, &mut p) }
            .as_bool()
            .then_some(p)
    }

    pub(crate) fn add_popup(&self, popup: Weak<PopupInner>) {
        let mut popups = self.popups.borrow_mut();
        popups.retain(|p| p.strong_count() > 0);
        popups.push(popup);
    }

    /// Its popups' windows that are still there.
    pub(crate) fn popups(&self) -> Vec<Rc<PopupInner>> {
        self.popups
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect()
    }

    /// The shown popup that takes the pointer at a point of the screen.
    fn popup_at(&self, p: POINT) -> Option<Rc<PopupInner>> {
        self.popups().into_iter().find(|w| {
            w.input_hwnd().is_some()
                && w.plate().is_some_and(|r| {
                    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
                })
        })
    }

    /// Whether the pointer is now over this window's client area or one of
    /// its popups that take it: that one hears it next.
    fn pointer_is_ours(&self) -> bool {
        let Some(hwnd) = self.hwnd.get() else {
            return false;
        };
        let mut p = POINT::default();
        // SAFETY: plain queries; the point and the rectangle are valid
        // slots.
        unsafe {
            if GetCursorPos(&mut p).is_err() {
                return false;
            }
            let under = WindowFromPoint(p);
            if self.popups().iter().any(|w| w.input_hwnd() == Some(under)) {
                return true;
            }
            let mut client = RECT::default();
            let mut at = p;
            under == hwnd
                && ScreenToClient(hwnd, &mut at).as_bool()
                && GetClientRect(hwnd, &mut client).is_ok()
                && at.x >= client.left
                && at.x < client.right
                && at.y >= client.top
                && at.y < client.bottom
        }
    }

    /// The window moved: its shown popups go with it, or are laid out
    /// again where they stay.
    fn moved(&self) {
        for p in self.popups().into_iter().filter(|p| p.shown()) {
            if let Some(f) = p.stays() {
                f();
            } else if let Err(e) = p.place() {
                if let Some(ui) = Ui::current() {
                    ui.report(&e);
                }
            }
        }
    }

    /// The pointer moved on a popup's plate, to (`x`, `y`) in this window.
    pub(crate) fn pointer_moved(self: &Rc<Self>, x: f32, y: f32) {
        let events = self.input.borrow_mut().pointer_move(x, y);
        self.deliver(events);
    }

    /// A press (`down`) or a release on a popup's plate, at (`x`, `y`) in
    /// this window; `from` is the popup's window, which keeps the pointer
    /// while the press lasts.
    pub(crate) fn pointer_button(self: &Rc<Self>, x: f32, y: f32, down: bool, from: HWND) {
        let events = if down {
            self.capture_to.set(Some(from));
            // SAFETY: reads the time of the message being handled.
            let time = unsafe { GetMessageTime() } as u32;
            self.input.borrow_mut().pointer_down(x, y, time)
        } else {
            self.input.borrow_mut().pointer_up(x, y)
        };
        self.deliver(events);
    }

    /// The pointer left a popup's plate: it left the window too, unless it
    /// went to the window or to another of its popups.
    pub(crate) fn pointer_left(self: &Rc<Self>) {
        if self.pointer_is_ours() {
            return;
        }
        let events = self.input.borrow_mut().pointer_leave();
        self.deliver(events);
    }

    /// A popup's window lost the pointer it kept.
    pub(crate) fn popup_capture_lost(self: &Rc<Self>, from: HWND) {
        if self.capture_to.get() == Some(from) {
            self.capture_lost();
        }
    }

    /// The wheel on a popup (`lparam`: a point on the screen).
    pub(crate) fn wheel_from(
        self: &Rc<Self>,
        wparam: WPARAM,
        lparam: LPARAM,
        sideways: bool,
    ) -> bool {
        self.wheel(wparam, lparam, sideways)
    }

    /// A context menu asked for on a popup.
    pub(crate) fn context_menu_from(self: &Rc<Self>, lparam: LPARAM) {
        self.context_menu(lparam);
    }

    /// Sets the pointer's shape as the input says.
    pub(crate) fn cursor_now(&self) {
        self.set_cursor();
    }

    /// Answers `WM_GETOBJECT` for the popup window `hwnd` that shows
    /// `part`.
    pub(crate) fn answer_popup(
        &self,
        part: NodeId,
        hwnd: HWND,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        let hub = self.access.borrow().clone()?;
        hub.answer_part(part, hwnd, wparam, lparam)
    }

    /// The popup window `hwnd` that showed `part` is going.
    pub(crate) fn popup_closed(&self, part: NodeId, hwnd: HWND) {
        let hub = self.access.borrow().clone();
        if let Some(hub) = hub {
            hub.part_closed(part, hwnd);
        }
    }

    /// The shown popup that shows `part`.
    pub(crate) fn popup_of(&self, part: NodeId) -> Option<Rc<PopupInner>> {
        self.popups()
            .into_iter()
            .find(|p| p.part() == Some(part) && p.shown())
    }

    /// Capture, IME, focus ring and access keys as the input state says.
    fn sync(self: &Rc<Self>) {
        let Some(hwnd) = self.hwnd.get() else {
            return;
        };
        let (capturing, ring, tips, text) = {
            let input = self.input.borrow();
            (
                input.capturing(),
                input.ring(),
                input.tips(),
                input.focused_text(),
            )
        };
        // A press on a popup: its window keeps the pointer.
        let keeper = self
            .capture_to
            .get()
            // SAFETY: a plain query.
            .filter(|&h| unsafe { IsWindow(Some(h)) }.as_bool())
            .unwrap_or(hwnd);
        // SAFETY: plain calls on this thread's live windows. Releasing the
        // capture sends WM_CAPTURECHANGED, which finds nothing pressed.
        unsafe {
            if capturing {
                if GetCapture() != keeper {
                    SetCapture(keeper);
                }
                self.held.set(Some(keeper));
            } else if let Some(held) = self.held.take() {
                if GetCapture() == held {
                    let _ = ReleaseCapture();
                }
            }
        }
        if text != self.ime.replace(text) {
            ime_on(hwnd, text);
            if text {
                self.place_ime();
            }
        }
        let scale = self.scale.get();
        if let Some(ui) = Ui::current() {
            let reduced = ui.motion().reduced();
            // In the window of the popup its element is in, if it has one.
            let host = ring
                .and_then(|r| r.part)
                .and_then(|p| self.popup_of(p))
                .map(|p| p.host().clone());
            let drawn = self
                .overlay
                .ring_in(host.as_ref())
                .and_then(|()| {
                    let accent = accent_seen(ui.accent(), self.theme.get());
                    self.overlay.colour(accent)
                })
                .and_then(|()| self.overlay.ring(ring, scale, reduced))
                .and_then(|()| {
                    self.overlay
                        .tips(&ui, &tips, self.theme.get(), scale, self.size.get())
                });
            if let Err(e) = drawn {
                ui.report(&e);
            }
        }
    }

    /// A point in the client area (physical pixels in `lparam`), DIPs.
    fn point(&self, lparam: LPARAM) -> (f32, f32) {
        let scale = self.scale.get();
        let x = f32::from((lparam.0 & 0xFFFF) as u16 as i16);
        let y = f32::from(((lparam.0 >> 16) & 0xFFFF) as u16 as i16);
        (x / scale, y / scale)
    }

    /// A point on the screen (physical pixels in `lparam`), in the client
    /// area, DIPs.
    fn screen_point(&self, lparam: LPARAM) -> Option<(f32, f32)> {
        let hwnd = self.hwnd.get()?;
        let mut p = POINT {
            x: i32::from((lparam.0 & 0xFFFF) as u16 as i16),
            y: i32::from(((lparam.0 >> 16) & 0xFFFF) as u16 as i16),
        };
        // On a popup: where it shows that point of the window.
        if let Some(popup) = self.popup_at(p) {
            return popup.to_window(p);
        }
        // SAFETY: `p` is a valid in and out slot.
        unsafe { ScreenToClient(hwnd, &mut p) }.as_bool().then(|| {
            let scale = self.scale.get();
            (p.x as f32 / scale, p.y as f32 / scale)
        })
    }

    fn mouse_move(self: &Rc<Self>, lparam: LPARAM) {
        let Some(hwnd) = self.hwnd.get() else {
            return;
        };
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
        let (x, y) = self.point(lparam);
        let events = self.input.borrow_mut().pointer_move(x, y);
        self.deliver(events);
    }

    fn mouse_leave(self: &Rc<Self>) {
        self.tracking.set(false);
        // To one of its popups: that one hears it next.
        if self
            .popups()
            .iter()
            .any(|p| p.shown() && p.input_hwnd().is_some())
            && self.pointer_is_ours()
        {
            return;
        }
        let events = self.input.borrow_mut().pointer_leave();
        self.deliver(events);
    }

    /// The thickness of the frame that resizes it, physical pixels: along
    /// its top inside its own title bar, and how far a maximized window
    /// reaches past the screen.
    fn frame(&self, hwnd: HWND) -> i32 {
        // SAFETY: plain calls on a live window.
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
        }
    }

    /// The window's menu over its own title bar, placed and laid out as
    /// Windows places and lays out its own over a caption, which it does
    /// not know is there. Windows does both in the window's own direction:
    /// a bar with its caption buttons at the left reads right to left, as
    /// a mirrored window's caption does. Right-clicked on the bar, at `at`
    /// (a point on the screen), opening the way the bar reads. For
    /// Alt+Space, from the bar's foot under its mark, as from under a
    /// caption's icon (left alone, Windows drops it a caption of its own
    /// height down, across the bar): hanging out past the mark where
    /// Windows' own words read right to left, in over the bar where they
    /// read left to right, its first item lit. Its items as Windows readies
    /// them for the window's state; the one chosen is carried out as if
    /// Windows had shown the menu. False without a title bar of its own.
    fn window_menu(&self, hwnd: HWND, at: Option<POINT>) -> bool {
        let Some(band) = self.title_bar.get() else {
            return false;
        };
        let mirrored = self.input.try_borrow().is_ok_and(|input| {
            input
                .target_at(1.0, band / 2.0)
                .is_some_and(|t| t.what.caption.is_some())
        });
        // SAFETY: plain calls on the live window and its own menu; the
        // point and the rectangle live through the calls.
        unsafe {
            let mut origin = POINT::default();
            let mut client = RECT::default();
            if !ClientToScreen(hwnd, &mut origin).as_bool()
                || GetClientRect(hwnd, &mut client).is_err()
            {
                return false;
            }
            // Where the menu starts, or ends (`ends`), the way the bar
            // reads; on the screen the other way round when it is mirrored.
            let (x, y, ends) = match at {
                Some(p) => (p.x, p.y, false),
                None => {
                    let scale = self.scale.get();
                    let out = windows_reads_rtl();
                    let inset = if out {
                        title_bar::PAD + title_bar::MARK
                    } else {
                        title_bar::PAD
                    };
                    let inset = (inset * scale).round() as i32;
                    let x = if mirrored {
                        origin.x + client.right - inset
                    } else {
                        origin.x + inset
                    };
                    (x, origin.y + (band * scale).round() as i32, out)
                }
            };
            let align = if ends == mirrored {
                TPM_LEFTALIGN
            } else {
                TPM_RIGHTALIGN
            };
            let menu = GetSystemMenu(hwnd, false);
            let maximized = IsZoomed(hwnd).as_bool();
            for (item, on) in [
                (SC_RESTORE, maximized),
                (SC_MOVE, !maximized),
                (SC_SIZE, !maximized && !self.fixed),
                (SC_MINIMIZE, true),
                (SC_MAXIMIZE, !maximized && !self.fixed),
                (SC_CLOSE, true),
            ] {
                let _ = EnableMenuItem(menu, item, if on { MF_ENABLED } else { MF_GRAYED });
            }
            let layout = if mirrored {
                TPM_LAYOUTRTL
            } else {
                TPM_LEFTALIGN
            };
            if at.is_none() {
                // Its first item lit, as Windows opens it from the keyboard:
                // the menu reads the key before anything else does.
                let _ = PostMessageW(
                    Some(hwnd),
                    WM_KEYDOWN,
                    WPARAM(usize::from(VK_DOWN.0)),
                    LPARAM(1),
                );
            }
            let chosen = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_TOPALIGN | align | layout,
                x,
                y,
                None,
                hwnd,
                None,
            );
            if chosen.0 != 0 {
                let _ = PostMessageW(
                    Some(hwnd),
                    WM_SYSCOMMAND,
                    WPARAM(chosen.0 as usize),
                    LPARAM(0),
                );
            }
        }
        true
    }

    /// What is at a point on the screen (`lparam`) of its own title bar's
    /// band, for `WM_NCHITTEST` (see the module).
    fn hit(&self, hwnd: HWND, lparam: LPARAM) -> u32 {
        let (Some(band), Some((x, y))) = (self.title_bar.get(), self.screen_point(lparam)) else {
            return HTCLIENT;
        };
        let scale = self.scale.get();
        // SAFETY: plain query of a live window.
        let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
        let frame = self.frame(hwnd) as f32;
        if !maximized && !self.fixed && y * scale < frame {
            let w = self.size.get().0 * scale;
            return if x * scale < 2.0 * frame {
                HTTOPLEFT
            } else if x * scale > w - 2.0 * frame {
                HTTOPRIGHT
            } else {
                HTTOP
            };
        }
        if y >= band {
            return HTCLIENT;
        }
        let Ok(input) = self.input.try_borrow() else {
            return HTCLIENT;
        };
        match input.target_at(x, y).map(|t| t.what.caption) {
            Some(Some(Caption::Minimize)) => HTMINBUTTON,
            Some(Some(Caption::Maximize)) => HTMAXBUTTON,
            Some(Some(Caption::Close)) => HTCLOSE,
            Some(None) => HTCLIENT,
            None => HTCAPTION,
        }
    }

    /// The pointer moved over its frame (a point on the screen, and what
    /// `WM_NCHITTEST` said is there): over its title bar, as over the
    /// client area; over a band that resizes it, over nothing.
    fn caption_move(self: &Rc<Self>, lparam: LPARAM, hit: u32) {
        let Some(hwnd) = self.hwnd.get() else {
            return;
        };
        if !self.tracking_caption.replace(true) {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE | TME_NONCLIENT,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: the structure lives through the call.
            let _ = unsafe { TrackMouseEvent(&mut track) };
        }
        let over = matches!(hit, HTCAPTION | HTMINBUTTON | HTMAXBUTTON | HTCLOSE);
        let events = match self.screen_point(lparam) {
            Some((x, y)) if over => self.input.borrow_mut().pointer_move(x, y),
            _ => self.input.borrow_mut().pointer_leave(),
        };
        self.deliver(events);
    }

    fn caption_leave(self: &Rc<Self>) {
        self.tracking_caption.set(false);
        let events = self.input.borrow_mut().pointer_leave();
        self.deliver(events);
    }

    /// The primary button went down or up on a caption button (a point on
    /// the screen).
    fn caption_button(self: &Rc<Self>, lparam: LPARAM, down: bool) {
        let Some((x, y)) = self.screen_point(lparam) else {
            return;
        };
        let events = if down {
            // SAFETY: reads the time of the message being handled.
            let time = unsafe { GetMessageTime() } as u32;
            self.input.borrow_mut().pointer_down(x, y, time)
        } else {
            self.input.borrow_mut().pointer_up(x, y)
        };
        self.deliver(events);
    }

    /// Tells the app when it was maximized or restored, or became active
    /// or inactive.
    fn frame_changed(self: &Rc<Self>, maximized: bool, active: bool) {
        let was = (
            self.maximized.replace(maximized),
            self.active.replace(active),
        );
        if was != (maximized, active) {
            self.deliver(vec![Event::Frame { maximized, active }]);
        }
    }

    fn button(self: &Rc<Self>, lparam: LPARAM, down: bool) {
        let (x, y) = self.point(lparam);
        let events = if down {
            self.capture_to.set(None);
            // SAFETY: reads the time of the message being handled.
            let time = unsafe { GetMessageTime() } as u32;
            self.input.borrow_mut().pointer_down(x, y, time)
        } else {
            self.input.borrow_mut().pointer_up(x, y)
        };
        self.deliver(events);
    }

    fn capture_lost(self: &Rc<Self>) {
        self.held.set(None);
        let events = self.input.borrow_mut().capture_lost();
        self.deliver(events);
    }

    /// Whether a scroll node took the wheel.
    fn wheel(self: &Rc<Self>, wparam: WPARAM, lparam: LPARAM, sideways: bool) -> bool {
        let Some((x, y)) = self.screen_point(lparam) else {
            return false;
        };
        let turned = f32::from(((wparam.0 >> 16) & 0xFFFF) as u16 as i16) / WHEEL_DELTA as f32;
        // The wheel turned away from the user scrolls up; tilted right,
        // right.
        let notches = if sideways {
            (turned, 0.0)
        } else {
            (0.0, -turned)
        };
        let shift = wparam.0 & MK_SHIFT != 0;
        let (events, used) = self.input.borrow_mut().wheel(x, y, notches, shift);
        self.deliver(events);
        used
    }

    fn set_cursor(&self) {
        let id = match self.input.borrow().cursor() {
            Cursor::Arrow => IDC_ARROW,
            Cursor::Hand => IDC_HAND,
            Cursor::Text => IDC_IBEAM,
            Cursor::ResizeColumn => IDC_SIZEWE,
            Cursor::ResizeRow => IDC_SIZENS,
            Cursor::ResizeFalling => IDC_SIZENWSE,
            Cursor::ResizeRising => IDC_SIZENESW,
            Cursor::Move => IDC_SIZEALL,
            Cursor::Cross => IDC_CROSS,
            Cursor::NotAllowed => IDC_NO,
        };
        // SAFETY: a system cursor, shared and never destroyed.
        unsafe {
            if let Ok(cursor) = LoadCursorW(None, id) {
                SetCursor(Some(cursor));
            }
        }
    }

    /// Whether the input used the key.
    fn key(self: &Rc<Self>, wparam: WPARAM, lparam: LPARAM, down: bool) -> bool {
        let key = Key(wparam.0 as u16);
        let (events, used) = if down {
            let repeat = lparam.0 & (1 << 30) != 0;
            let chord = Chord::new(mods(lparam), key);
            self.input.borrow_mut().key_down(chord, repeat)
        } else {
            self.input.borrow_mut().key_up(key)
        };
        self.deliver(events);
        used
    }

    /// A character typed (with Alt held: `alt`); whether the input used it.
    fn typed(self: &Rc<Self>, wparam: WPARAM, alt: bool) -> bool {
        let unit = wparam.0 as u16;
        let c = match unit {
            0xD800..=0xDBFF => {
                self.high.set(Some(unit));
                return true;
            }
            0xDC00..=0xDFFF => match self.high.take() {
                Some(high) => char::decode_utf16([high, unit]).next().and_then(|c| c.ok()),
                None => None,
            },
            _ => {
                self.high.set(None);
                char::from_u32(u32::from(unit))
            }
        };
        let Some(c) = c else {
            return true;
        };
        let (events, used) = if alt {
            self.input.borrow_mut().alt_char(c)
        } else {
            self.input.borrow_mut().char(c)
        };
        self.deliver(events);
        used
    }

    fn activated(self: &Rc<Self>, active: bool) {
        let events = self.input.borrow_mut().activate(active);
        self.deliver(events);
    }

    fn context_menu(self: &Rc<Self>, lparam: LPARAM) {
        // From the keyboard the point is (-1, -1).
        let at = if lparam.0 as i32 == -1 {
            None
        } else {
            self.screen_point(lparam)
        };
        let events = self.input.borrow_mut().context_menu(at);
        self.deliver(events);
    }

    /// Puts the IME's composition window at the caret and its candidates
    /// beside it.
    fn place_ime(&self) {
        let (Some(hwnd), Some(caret)) = (self.hwnd.get(), self.caret.get()) else {
            return;
        };
        let scale = self.scale.get();
        let px = |v: f32| (v * scale).round() as i32;
        let at = POINT {
            x: px(caret.x),
            y: px(caret.y),
        };
        let area = RECT {
            left: px(caret.x),
            top: px(caret.y),
            right: px(caret.x + caret.w),
            bottom: px(caret.y + caret.h),
        };
        // SAFETY: the context is this window's and released here; the
        // forms live through the calls.
        unsafe {
            let himc = ImmGetContext(hwnd);
            if himc.is_invalid() {
                return;
            }
            let form = COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: at,
                rcArea: area,
            };
            let _ = ImmSetCompositionWindow(himc, &form);
            let candidates = CANDIDATEFORM {
                dwIndex: 0,
                dwStyle: CFS_EXCLUDE,
                ptCurrentPos: POINT {
                    x: at.x,
                    y: area.bottom,
                },
                rcArea: area,
            };
            let _ = ImmSetCandidateWindow(himc, &candidates);
            let _ = ImmReleaseContext(hwnd, himc);
        }
    }

    fn ime_composition(self: &Rc<Self>, lparam: LPARAM) {
        let Some(hwnd) = self.hwnd.get() else {
            return;
        };
        let flags = lparam.0 as u32;
        let mut events = Vec::new();
        // SAFETY: the context is this window's and released here.
        unsafe {
            let himc = ImmGetContext(hwnd);
            if himc.is_invalid() {
                return;
            }
            if flags & GCS_RESULTSTR.0 != 0 {
                let (text, _) = composition(himc, GCS_RESULTSTR);
                events.extend(self.input.borrow_mut().commit(text));
            }
            if flags & GCS_COMPSTR.0 != 0 {
                let (text, units) = composition(himc, GCS_COMPSTR);
                let caret = if flags & GCS_CURSORPOS.0 != 0 {
                    let at = ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0).max(0);
                    char::decode_utf16(units.into_iter().take(at as usize)).count()
                } else {
                    text.chars().count()
                };
                events.extend(self.input.borrow_mut().compose(text, caret));
            }
            let _ = ImmReleaseContext(hwnd, himc);
        }
        self.deliver(events);
    }

    fn drop_composition(&self) {
        let Some(hwnd) = self.hwnd.get() else {
            return;
        };
        // SAFETY: the context is this window's and released here.
        unsafe {
            let himc = ImmGetContext(hwnd);
            if !himc.is_invalid() {
                let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                let _ = ImmReleaseContext(hwnd, himc);
            }
        }
    }

    fn ime_ended(self: &Rc<Self>) {
        let events = self.input.borrow_mut().compose(String::new(), 0);
        self.deliver(events);
    }

    /// Says to [`Window::on_seen`] that it came into view or went out of
    /// it.
    fn set_seen(&self, seen: bool) {
        if self.seen.replace(seen) == seen {
            return;
        }
        let f = self.on_seen.borrow().clone();
        if let Some(f) = f {
            f(seen);
        }
    }

    fn destroyed(&self) {
        self.set_seen(false);
        let hub = self.access.borrow_mut().take();
        if let Some(hub) = hub {
            hub.closed();
        }
        self.hwnd.set(None);
        let closed = self.closed.borrow_mut().take();
        if let Some(f) = closed {
            f();
        }
    }
}

impl Drop for WindowInner {
    fn drop(&mut self) {
        if let Some(hwnd) = self.hwnd.take() {
            if let Some(ui) = Ui::current() {
                ui.windows.borrow_mut().remove(&key(hwnd));
            }
            // UI Automation lets go of the window before it goes.
            if let Some(hub) = self.access.get_mut().take() {
                hub.closed();
            }
            // SAFETY: the window belongs to this thread and is destroyed once.
            unsafe {
                if IsWindow(Some(hwnd)).as_bool() {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }
}

/// Shift was held with the wheel (winuser.h's `MK_SHIFT`).
const MK_SHIFT: usize = 0x0004;
/// The pointer left the non-client area (winuser.h's `WM_NCMOUSELEAVE`).
const WM_NCMOUSELEAVE: u32 = 0x02A2;

/// The pointer left the client area (winuser.h's `WM_MOUSELEAVE`; the
/// crate has it among the common controls).
const WM_MOUSELEAVE: u32 = 0x02A3;

thread_local! {
    /// The window in front before one of this thread's took the front.
    static BEFORE: Cell<isize> = const { Cell::new(0) };
}

/// Gives the front back to the window that had it before a hidden window of
/// this thread took it ([`Window::take_foreground`]); when that one is gone,
/// to the topmost of the others. Nothing when the front is elsewhere already
/// or with a window that shows: for those Windows does it when they go.
pub fn give_foreground_back() {
    // SAFETY: plain queries and a request.
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid()
            || IsWindowVisible(front).as_bool()
            || GetWindowThreadProcessId(front, None) != GetCurrentThreadId()
        {
            return;
        }
        let before = HWND(BEFORE.get() as *mut _);
        let to = if usable(before) { before } else { topmost() };
        let _ = SetForegroundWindow(to);
    }
}

/// The user can go to it: it shows, is not minimised or on another desktop,
/// and no dialog holds it.
fn usable(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: plain queries; the value lives through the call.
    unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        cloaked == 0
            && IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
            && IsWindowEnabled(hwnd).as_bool()
    }
}

/// The topmost window the user can go to, but bars and other tools; the
/// desktop when there is none.
fn topmost() -> HWND {
    unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the caller's, which waits for the walk.
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if ex & (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) != 0 || !usable(hwnd) {
                return true.into();
            }
            *(found.0 as *mut HWND) = hwnd;
        }
        false.into()
    }
    let mut found = HWND::default();
    // SAFETY: the pointer outlives the walk; `each` stops it with an error
    // that says nothing.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM((&raw mut found) as isize));
        if found.is_invalid() {
            found = GetShellWindow();
        }
    }
    found
}

/// The work area of the monitor most of `hwnd` is on, pixels.
fn work_area(hwnd: HWND) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries; the structure's size is set.
    unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) }
        .as_bool()
        .then_some(info.rcWork)
}

/// `r` moved to the middle of `area`: where one that asks something first
/// (an installer, a tour) opens, as Windows' own do.
fn middle(r: RECT, area: RECT) -> RECT {
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    let left = area.left + (area.right - area.left - width) / 2;
    let top = area.top + (area.bottom - area.top - height) / 2;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// `r` moved, and made smaller if it must be, to lie within `area`.
fn within(r: RECT, area: RECT) -> RECT {
    let width = (r.right - r.left).min(area.right - area.left);
    let height = (r.bottom - r.top).min(area.bottom - area.top);
    let left = r.left.clamp(area.left, area.right - width);
    let top = r.top.clamp(area.top, area.bottom - height);
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// `r` with its corner at the origin: a work area as a window placement's
/// coordinates have it.
fn at_origin(r: RECT) -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: r.right - r.left,
        bottom: r.bottom - r.top,
    }
}

/// `r` sized `want` from its top-left corner; no larger than `work`; moved
/// back into it as far as growing took it out.
fn grown(r: RECT, want: (i32, i32), work: Option<RECT>) -> RECT {
    let (mut w, mut h) = want;
    let (mut x, mut y) = (r.left, r.top);
    if let Some(work) = work {
        w = w.min(work.right - work.left);
        h = h.min(work.bottom - work.top);
        // Only what growing took over the edge: a window that hung over it
        // before (or is off every screen) is left there.
        let back = |at: i32, old: i32, new: i32, end: i32| {
            let over = (at + new - end).clamp(0, (new - old).max(0));
            at - over
        };
        x = back(x, r.right - r.left, w, work.right);
        y = back(y, r.bottom - r.top, h, work.bottom);
    }
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// Windows' input settings at `scale`, in DIPs.
fn settings(scale: f32) -> Settings {
    let dpi = (scale * 96.0).round() as u32;
    // SAFETY: plain metric and setting queries; each value is a u32
    // written to its slot.
    unsafe {
        let metric = |i| GetSystemMetricsForDpi(i, dpi) as f32 / scale;
        let read = |what, default: u32| {
            let mut v = default;
            let _ = SystemParametersInfoW(
                what,
                0,
                Some((&raw mut v).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
            v
        };
        let lines = read(SPI_GETWHEELSCROLLLINES, 3);
        Settings {
            drag: (metric(SM_CXDRAG), metric(SM_CYDRAG)),
            double_click: (metric(SM_CXDOUBLECLK) / 2.0, metric(SM_CYDOUBLECLK) / 2.0),
            double_click_ms: GetDoubleClickTime(),
            // WHEEL_PAGESCROLL: a page a notch.
            wheel_lines: (lines != u32::MAX).then_some(lines),
            wheel_chars: read(SPI_GETWHEELSCROLLCHARS, 3),
        }
    }
}

/// The modifiers held with a key (`lparam` says whether Alt is).
fn mods(lparam: LPARAM) -> Mods {
    // SAFETY: reads this thread's key state.
    let down = |vk: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(vk.0)) } < 0;
    Mods {
        ctrl: down(VK_CONTROL),
        shift: down(VK_SHIFT),
        alt: lparam.0 & (1 << 29) != 0 || down(VK_MENU),
    }
}

/// Turns the window's IME on (its default context) or off (none).
fn ime_on(hwnd: HWND, on: bool) {
    // SAFETY: a plain call on a live window; no context is handed over.
    let _ =
        unsafe { ImmAssociateContextEx(hwnd, HIMC::default(), if on { IACE_DEFAULT } else { 0 }) };
}

/// A composition string and its UTF-16 units.
///
/// # Safety
/// `himc` is a context taken with `ImmGetContext` and not yet released.
unsafe fn composition(himc: HIMC, which: IME_COMPOSITION_STRING) -> (String, Vec<u16>) {
    // SAFETY: the first call asks the size in bytes; the second writes at
    // most that many into the buffer.
    unsafe {
        let bytes = ImmGetCompositionStringW(himc, which, None, 0);
        if bytes <= 0 {
            return (String::new(), Vec::new());
        }
        let mut units = vec![0u16; bytes as usize / 2];
        let got =
            ImmGetCompositionStringW(himc, which, Some(units.as_mut_ptr().cast()), bytes as u32);
        units.truncate(got.max(0) as usize / 2);
        (String::from_utf16_lossy(&units), units)
    }
}

fn find(hwnd: HWND) -> Option<Rc<WindowInner>> {
    let ui = Ui::current()?;
    let found = ui.windows.borrow().get(&key(hwnd)).and_then(Weak::upgrade);
    found
}

fn forget(hwnd: HWND) -> Option<Rc<WindowInner>> {
    let ui = Ui::current()?;
    let found = ui.windows.borrow_mut().remove(&key(hwnd));
    found.and_then(|w| w.upgrade())
}

fn check_device() {
    if let Some(ui) = Ui::current() {
        if let Err(e) = ui.check_device() {
            ui.report(&e);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let hooks: Vec<Hook> = find(hwnd)
        .map(|w| {
            w.hooks
                .borrow()
                .iter()
                .filter(|(m, _)| *m == msg)
                .map(|(_, f)| Rc::clone(f))
                .collect()
        })
        .unwrap_or_default();
    for f in hooks {
        f(wparam.0, lparam.0);
    }
    match msg {
        // No GDI: the visuals cover the client area.
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            if let Some(w) = find(hwnd) {
                let minimized = wparam.0 as u32 == SIZE_MINIMIZED;
                if !minimized {
                    w.client_resized();
                    w.frame_changed(wparam.0 as u32 == SIZE_MAXIMIZED, w.active.get());
                }
                // SAFETY: a plain query on this window.
                w.set_seen(!minimized && unsafe { IsWindowVisible(hwnd) }.as_bool());
            }
        }
        // Sent before it is shown or hidden.
        WM_SHOWWINDOW => {
            if let Some(w) = find(hwnd) {
                // SAFETY: a plain query on this window.
                w.set_seen(wparam.0 != 0 && !unsafe { IsIconic(hwnd) }.as_bool());
            }
        }
        WM_MOVE => {
            if let Some(w) = find(hwnd) {
                w.moved();
            }
        }
        WM_ACTIVATE => {
            if let Some(w) = find(hwnd) {
                w.frame_changed(w.maximized.get(), wparam.0 & 0xFFFF != 0);
            }
        }
        // Its own title bar: no caption, the client area from the top.
        WM_NCCALCSIZE if find(hwnd).is_some_and(|w| w.title_bar.get().is_some()) => {
            // SAFETY: for this message `lparam` points to the proposed
            // rectangles (`wparam` set) or to the window's rectangle; the
            // default handling fills in the client area, whose top is put
            // back.
            unsafe {
                let top: *mut i32 = if wparam.0 != 0 {
                    &raw mut (*(lparam.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0].top
                } else {
                    &raw mut (*(lparam.0 as *mut RECT)).top
                };
                let at = *top;
                let r = DefWindowProcW(hwnd, msg, wparam, lparam);
                let reach = match find(hwnd) {
                    Some(w) if IsZoomed(hwnd).as_bool() => w.frame(hwnd),
                    _ => 0,
                };
                *top = at + reach;
                return r;
            }
        }
        WM_NCHITTEST => {
            if let Some(w) = find(hwnd).filter(|w| w.title_bar.get().is_some()) {
                // SAFETY: the default handling finds the frame's edges.
                let hit = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
                if hit.0 as u32 != HTCLIENT {
                    let edge = (HTSIZEFIRST..=HTSIZELAST).contains(&(hit.0 as u32));
                    return if edge && w.fixed {
                        LRESULT(HTBORDER as isize)
                    } else {
                        hit
                    };
                }
                return LRESULT(w.hit(hwnd, lparam) as isize);
            }
        }
        WM_NCMOUSEMOVE => {
            if let Some(w) = find(hwnd).filter(|w| w.title_bar.get().is_some()) {
                w.caption_move(lparam, wparam.0 as u32);
            }
        }
        WM_NCMOUSELEAVE => {
            if let Some(w) = find(hwnd).filter(|w| w.title_bar.get().is_some()) {
                w.caption_leave();
            }
        }
        // Right-clicked on its own title bar: the window's menu at the
        // pointer (Windows, which does not take the bar for a caption,
        // shows none).
        WM_NCRBUTTONUP if wparam.0 as u32 == HTCAPTION => {
            if let Some(w) = find(hwnd) {
                let at = POINT {
                    x: i32::from((lparam.0 & 0xFFFF) as u16 as i16),
                    y: i32::from(((lparam.0 >> 16) & 0xFFFF) as u16 as i16),
                };
                if w.window_menu(hwnd, Some(at)) {
                    return LRESULT(0);
                }
            }
        }
        // A caption button it draws: pressed and invoked as any other node,
        // not by Windows (which would draw its own).
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK | WM_NCLBUTTONUP
            if matches!(wparam.0 as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE) =>
        {
            if let Some(w) = find(hwnd).filter(|w| w.title_bar.get().is_some()) {
                w.caption_button(lparam, msg != WM_NCLBUTTONUP);
                return LRESULT(0);
            }
        }
        WM_DPICHANGED => {
            if let Some(w) = find(hwnd) {
                // SAFETY: for this message `lparam` points to the suggested
                // window rectangle.
                let rect = unsafe { &*(lparam.0 as *const RECT) };
                w.dpi_changed((wparam.0 & 0xFFFF) as u32, rect);
                return LRESULT(0);
            }
        }
        WM_POWERBROADCAST => {
            let event = wparam.0 as u32;
            if event == PBT_APMRESUMEAUTOMATIC || event == PBT_APMRESUMESUSPEND {
                check_device();
            }
        }
        // A remote session starts or ends with a display change.
        WM_DISPLAYCHANGE => {
            check_device();
            refresh_glass();
        }
        // A new DWM forgets what windows asked of it.
        WM_DWMCOMPOSITIONCHANGED => {
            if let Some(w) = find(hwnd).filter(|w| w.host_backdrop.get()) {
                ask_host_backdrop(hwnd);
                if let Some(ui) = Ui::current() {
                    if let Some(glass) = ui.glass_made() {
                        glass.renew_host(&ui);
                    }
                }
                drop(w);
            }
        }
        WM_MOUSEMOVE => {
            if let Some(w) = find(hwnd) {
                w.mouse_move(lparam);
                return LRESULT(0);
            }
        }
        WM_MOUSELEAVE => {
            if let Some(w) = find(hwnd) {
                w.mouse_leave();
                return LRESULT(0);
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP => {
            if let Some(w) = find(hwnd) {
                w.button(lparam, msg == WM_LBUTTONDOWN);
                return LRESULT(0);
            }
        }
        WM_CAPTURECHANGED if lparam.0 != hwnd.0 as isize => {
            if let Some(w) = find(hwnd) {
                w.capture_lost();
            }
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            if let Some(w) = find(hwnd) {
                if w.wheel(wparam, lparam, msg == WM_MOUSEHWHEEL) {
                    return LRESULT(0);
                }
            }
        }
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            if let Some(w) = find(hwnd) {
                w.set_cursor();
                return LRESULT(1);
            }
        }
        WM_KEYDOWN | WM_KEYUP => {
            if let Some(w) = find(hwnd) {
                w.key(wparam, lparam, msg == WM_KEYDOWN);
                return LRESULT(0);
            }
        }
        // Unused, Alt and F10 go on to Windows (Alt+F4, Alt+Space).
        WM_SYSKEYDOWN | WM_SYSKEYUP => {
            if let Some(w) = find(hwnd) {
                if w.key(wparam, lparam, msg == WM_SYSKEYDOWN) {
                    return LRESULT(0);
                }
            }
        }
        WM_CHAR => {
            if let Some(w) = find(hwnd) {
                w.typed(wparam, false);
                return LRESULT(0);
            }
        }
        // Alt+Space opens the window's menu; no other Alt+key beeps.
        WM_SYSCHAR if wparam.0 != usize::from(b' ') => {
            if let Some(w) = find(hwnd) {
                w.typed(wparam, true);
                return LRESULT(0);
            }
        }
        // Alt (or F10) on its own: the access keys, not the window's menu.
        WM_SYSCOMMAND if (wparam.0 & 0xFFF0) as u32 == SC_KEYMENU && lparam.0 == 0 => {
            return LRESULT(0);
        }
        // Alt+Space: the window's menu under its own title bar.
        WM_SYSCOMMAND
            if (wparam.0 & 0xFFF0) as u32 == SC_KEYMENU && lparam.0 == isize::from(b' ') =>
        {
            if find(hwnd).is_some_and(|w| w.window_menu(hwnd, None)) {
                return LRESULT(0);
            }
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            if let Some(w) = find(hwnd) {
                w.activated(msg == WM_SETFOCUS);
                w.access_changed();
            }
        }
        // UI Automation asks for the window's elements.
        WM_GETOBJECT => {
            let hub = find(hwnd).and_then(|w| w.access.borrow().clone());
            if let Some(answer) = hub.and_then(|h| h.answer(wparam, lparam)) {
                return answer;
            }
        }
        WM_ACCESS_CHANGED => {
            let hub = find(hwnd).and_then(|w| w.access.borrow().clone());
            if let Some(hub) = hub {
                hub.report();
            }
            return LRESULT(0);
        }
        WM_ACCESS_ACT => {
            let hub = find(hwnd).and_then(|w| w.access.borrow().clone());
            if let Some(hub) = hub {
                hub.acts();
            }
            return LRESULT(0);
        }
        WM_CONTEXTMENU => {
            if let Some(w) = find(hwnd) {
                // Right-clicked on its own title bar where nothing takes
                // input: the window's menu at the pointer, as on Windows'
                // own caption (Windows does not take the bar for one).
                let on_bar = lparam.0 as i32 != -1
                    && w.title_bar.get().is_some()
                    && w.hit(hwnd, lparam) == HTCAPTION;
                if on_bar {
                    let at = POINT {
                        x: i32::from((lparam.0 & 0xFFFF) as u16 as i16),
                        y: i32::from(((lparam.0 >> 16) & 0xFFFF) as u16 as i16),
                    };
                    w.window_menu(hwnd, Some(at));
                } else {
                    w.context_menu(lparam);
                }
                return LRESULT(0);
            }
        }
        // The app draws the composition where the text is.
        WM_IME_SETCONTEXT if wparam.0 != 0 => {
            if find(hwnd).is_some_and(|w| w.ime.get()) {
                let lparam = LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
                // SAFETY: the default handling, without the composition
                // window.
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
        }
        WM_IME_STARTCOMPOSITION => {
            if let Some(w) = find(hwnd).filter(|w| w.ime.get()) {
                w.place_ime();
                return LRESULT(0);
            }
        }
        WM_IME_COMPOSITION => {
            if let Some(w) = find(hwnd).filter(|w| w.ime.get()) {
                w.ime_composition(lparam);
                return LRESULT(0);
            }
        }
        WM_IME_ENDCOMPOSITION => {
            if let Some(w) = find(hwnd).filter(|w| w.ime.get()) {
                w.ime_ended();
                return LRESULT(0);
            }
        }
        // A contrast theme's colours are there: later than the word that
        // it is on.
        WM_SYSCOLORCHANGE => refresh_glass(),
        // Reduced motion, the wheel or the drag distance may have changed.
        WM_SETTINGCHANGE => {
            if let Some(ui) = Ui::current() {
                ui.motion().refresh();
            }
            refresh_glass();
            if let Some(w) = find(hwnd) {
                let scale = w.scale.get();
                w.input.borrow_mut().set_settings(settings(scale));
            }
        }
        WM_CLOSE => {
            let closing = find(hwnd).and_then(|w| w.closing.borrow().clone());
            if let Some(f) = closing {
                if !f() {
                    return LRESULT(0);
                }
            }
        }
        WM_GETMINMAXINFO => {
            if let Some((w, min)) = find(hwnd).and_then(|w| w.min_size.get().map(|m| (w, m))) {
                // SAFETY: for this message `lparam` points to the window's
                // limits; the frame is added as Windows adds it.
                unsafe {
                    let dpi = GetDpiForWindow(hwnd);
                    let scale = w.scale.get();
                    let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
                    let ex = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: (min.0 * scale).round() as i32,
                        bottom: (min.1 * scale).round() as i32,
                    };
                    if AdjustWindowRectExForDpi(&mut rect, style, false, ex, dpi).is_ok() {
                        if w.title_bar.get().is_some() {
                            rect.top = 0;
                        }
                        let info = &mut *(lparam.0 as *mut MINMAXINFO);
                        // A large size on a small screen: no larger than it.
                        let most = work_area(hwnd).map_or((i32::MAX, i32::MAX), |w| {
                            (w.right - w.left, w.bottom - w.top)
                        });
                        info.ptMinTrackSize.x = (rect.right - rect.left).min(most.0);
                        info.ptMinTrackSize.y = (rect.bottom - rect.top).min(most.1);
                        if w.fixed {
                            info.ptMaxTrackSize = info.ptMinTrackSize;
                        }
                        return LRESULT(0);
                    }
                }
            }
        }
        // The low four bits are Windows' own.
        WM_SYSCOMMAND
            if [SC_SIZE, SC_MAXIMIZE].contains(&(wparam.0 as u32 & 0xFFF0))
                && find(hwnd).is_some_and(|w| w.fixed) =>
        {
            return LRESULT(0);
        }
        WM_DESTROY => {
            if let Some(w) = forget(hwnd) {
                w.destroyed();
            }
        }
        _ => {}
    }
    // SAFETY: the default handling of a message of this window.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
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
    fn a_window_of_a_fixed_size_opens_in_the_middle_of_its_screen() {
        // A screen left of the first one, its taskbar at the bottom.
        let area = rect(-1920, 0, 0, 1032);
        let at = rect(-1890, 30, -1130, 550);
        assert_eq!(middle(at, area), rect(-1340, 256, -580, 776));
        // Larger than the screen: all of what fits, from its corner.
        let large = rect(0, 0, 2000, 1200);
        assert_eq!(within(middle(large, area), area), area);
    }
}
