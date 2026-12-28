//! VANTA's clock without the VANTA bar (`04` S2): while the bar is off, a
//! small surface over each Windows taskbar, beside its notification area
//! on the side where the apps are, as 0.1.0's clock was over the taskbar.
//!
//! Windows' own clock is hidden only by Windows' own switch ("Show time
//! and date in the System tray", Settings → Time & language → Date &
//! time; Windows 11 build 22621.2361 and later): VANTA writes nothing
//! and opens that page; the surfaces show only while Windows' clock is
//! off, and the option is not offered on older Windows
//! (`_dev/research/S2-clock.md`).
//!
//! Where each notification area is, and whether Windows' clock shows, is
//! read through UI Automation on a thread of its own (as
//! [`vanta_shell::tray`] reads it, never on the UI thread): when the mode
//! starts, at each minute's tick, when Windows' taskbar is made again and
//! when the screens change. The surfaces stay above the taskbar (raised
//! when another window comes to the front), hide while a window fills
//! their screen (`bar_full`'s rule) and do not show while the taskbar
//! hides itself, which would leave them alone over the desktop.
//! Clicking one opens the notification center with the calendar, as
//! Windows' clock does; right-clicking opens the clock's options.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{Align, Kind, Leaf, NodeId, Props, Size, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::tokens::radius;
use vanta_ui::view::{Build, View};
use vanta_ui::widgets::tip::Tips;
use vanta_ui::widgets::{Access, Base, Context, Drawing, Look, Plate, Role, Widget, CLEAR};
use vanta_ui::{Ui, Window};
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, SetWinEventHook, TreeScope_Descendants,
    UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId,
    UnhookWinEvent, HWINEVENTHOOK,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABM_GETSTATE, ABN_FULLSCREENAPP, ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetWindowRect, IsWindowVisible, RegisterWindowMessageW,
    SetWindowPos, EVENT_SYSTEM_FOREGROUND, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    WINEVENT_OUTOFCONTEXT, WM_APP, WM_DISPLAYCHANGE,
};
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use vanta_shell::appbar::AppBar;
use vanta_shell::flyouts::{self, Panel};
use vanta_shell::tracker;

/// Windows' own clock in its notification area (`vanta_shell::tray`'s).
const CLOCK_CLASS: &str = "SystemTray.OmniButton";
/// What the notification area's buttons and icons are named by.
const TRAY_IDS: [&str; 2] = ["SystemTrayIcon", "NotifyItemIcon"];
/// The AppBar notices to a surface.
const APPBAR: u32 = WM_APP + 1;
/// The hover plate's room above and below it on the taskbar, DIP.
const HOVER_INSET: f32 = vanta_ui::tokens::space::SCALE[1];

/// Whether Windows has its own switch for its clock (and so whether the
/// option is offered).
pub fn supported() -> bool {
    let w = vanta_core::os::caps::Windows::this();
    w.build > 22621 || (w.build == 22621 && w.revision >= 2361)
}

/// Whether Windows' clock showed when the taskbar was last read (it is
/// read when the mode starts; until then, yes).
pub fn windows_clock_shown() -> bool {
    STATE.with(|s| s.borrow().windows_clock)
}

/// Opens Windows' date and time settings, where its clock is switched
/// off.
pub fn open_windows_settings() {
    crate::report::open("ms-settings:dateandtime");
}

/// A taskbar as read: its window and place, its notification area's,
/// and whether Windows' clock is in it.
#[derive(Clone, Debug, PartialEq)]
struct Area {
    taskbar: isize,
    rect: RECT,
    tray: Option<RECT>,
    clock: bool,
}

/// One surface over a taskbar.
struct Surface {
    taskbar: isize,
    window: Window,
    _view: View,
    face: Face,
    _appbar: Option<AppBar>,
    rect: RECT,
    /// The mode it was drawn in: Windows' taskbar's then.
    theme: vanta_ui::tokens::Theme,
}

struct State {
    windows_clock: bool,
    surfaces: Vec<Surface>,
    ticks: Option<u64>,
    reading: bool,
    /// Read again once the read under way ends.
    again: bool,
    hook: Option<HWINEVENTHOOK>,
    width: Option<f32>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            windows_clock: true,
            surfaces: Vec::new(),
            ticks: None,
            reading: false,
            again: false,
            hook: None,
            width: None,
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// The mode is wanted: offered, chosen, and the VANTA bar off.
pub fn wanted() -> bool {
    supported() && super::clock::settings().free && !super::bar::on()
}

/// Where the clock stands now, one place per taskbar, physical pixels.
pub fn standing() -> Vec<RECT> {
    STATE.with(|s| s.borrow().surfaces.iter().map(|s| s.rect).collect())
}

/// The main taskbar read now: its place, its notification area's, and
/// whether Windows' clock is in it (physical pixels).
pub fn main_area() -> Option<(RECT, Option<RECT>, bool)> {
    areas().first().map(|a| (a.rect, a.tray, a.clock))
}

/// Whether the mode keeps the UI.
pub fn holds_ui() -> bool {
    STATE.with(|s| s.borrow().ticks.is_some())
}

/// Starts the mode on `ui` or ends it, as [`wanted`] says.
pub fn follow(ui: &Rc<Ui>) {
    if !wanted() {
        stop();
        return;
    }
    if STATE.with(|s| s.borrow().ticks.is_none()) {
        super::clock::start(ui);
        let id = super::clock::listen(ticked);
        STATE.with(|s| s.borrow_mut().ticks = Some(id));
        hook();
    }
    // Made again as the settings are now.
    let old = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.width = None;
        std::mem::take(&mut s.surfaces)
    });
    for s in old {
        s.window.close();
    }
    read(ui);
}

/// The clock's settings changed: the mode starts, follows them (its
/// surfaces measured again) or ends.
pub fn stop_or_follow() {
    if wanted() || holds_ui() {
        if let Some(app) = super::App::running() {
            app.follow_clock();
        }
    }
}

/// The accent is another: the surfaces, made in the one before, are made
/// again.
pub fn restyle() {
    if STATE.with(|s| !s.borrow().surfaces.is_empty()) {
        stop();
        stop_or_follow();
    }
}

/// Windows said that something of its look changed: the surfaces are made
/// again when its taskbar's mode is another.
pub fn look_changed() {
    let theme = super::bar::system_theme();
    if STATE.with(|s| s.borrow().surfaces.iter().any(|s| s.theme != theme)) {
        stop_or_follow();
    }
}

/// Ends the mode: its surfaces close.
pub fn stop() {
    let (surfaces, ticks, hook) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        (
            std::mem::take(&mut s.surfaces),
            s.ticks.take(),
            s.hook.take(),
        )
    });
    if let Some(id) = ticks {
        super::clock::forget(id);
    }
    if let Some(h) = hook {
        // SAFETY: the hook this thread set.
        unsafe {
            let _ = UnhookWinEvent(h);
        }
    }
    for s in surfaces {
        s.window.close();
    }
}

/// The clock ticked: the surfaces draw it again (and turn its cards);
/// at a new minute the taskbars are read again.
fn ticked(turned: Option<&[String]>) -> bool {
    if STATE.with(|s| s.borrow().ticks.is_none()) {
        return false;
    }
    let faces: Vec<Face> =
        STATE.with(|s| s.borrow().surfaces.iter().map(|s| s.face.clone()).collect());
    for face in &faces {
        if let Err(e) = face.redraw(turned) {
            crate::log::error("clock", &e);
        }
    }
    if super::clock::now().second == 0 || !super::clock::settings().seconds {
        if let Some(ui) = Ui::current() {
            read(&ui);
        }
    }
    true
}

/// Reads the taskbars on a thread of its own; the surfaces follow when
/// it is done.
fn read(ui: &Rc<Ui>) {
    let busy = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.reading {
            s.again = true;
            true
        } else {
            s.reading = true;
            false
        }
    });
    if busy {
        return;
    }
    let poster = match ui.poster() {
        Ok(p) => p,
        Err(e) => {
            crate::log::error("clock", &e);
            STATE.with(|s| s.borrow_mut().reading = false);
            return;
        }
    };
    let started = std::thread::Builder::new()
        .name("vanta-clock-taskbars".into())
        .spawn(move || {
            let areas = areas();
            poster.post(move || read_done(areas));
        });
    if let Err(e) = started {
        crate::log::error("clock", &e);
        STATE.with(|s| s.borrow_mut().reading = false);
    }
}

fn read_done(areas: Vec<Area>) {
    let again = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.reading = false;
        std::mem::take(&mut s.again)
    });
    let Some(ui) = Ui::current() else {
        return;
    };
    if let Err(e) = placed(&ui, &areas) {
        crate::log::error("clock", &e);
    }
    if again {
        read(&ui);
    }
}

/// The taskbars now (UI Automation, on the calling thread), in physical
/// pixels: the UI thread's, which places the surfaces.
fn areas() -> Vec<Area> {
    // SAFETY: this thread's own awareness, given back after.
    let was = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // SAFETY: COM on this thread for the read, given back after.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let read = read_areas().unwrap_or_default();
    if com {
        // SAFETY: paired with the call above.
        unsafe { CoUninitialize() };
    }
    if !was.is_invalid() {
        // SAFETY: the awareness this thread had.
        unsafe { SetThreadDpiAwarenessContext(was) };
    }
    read
}

fn taskbars() -> Vec<HWND> {
    let mut found = Vec::new();
    // SAFETY: lookups with static class names.
    unsafe {
        if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            found.push(h);
        }
        let mut after = None;
        while let Ok(h) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null()) {
            found.push(h);
            after = Some(h);
        }
    }
    found
}

fn read_areas() -> Result<Vec<Area>> {
    // SAFETY: COM calls on this thread's own UI Automation object; the
    // elements are read through a cache built with them.
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let cache = uia.CreateCacheRequest()?;
        cache.AddProperty(UIA_ClassNamePropertyId)?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
        let a = uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &TRAY_IDS[0].into())?;
        let b = uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &TRAY_IDS[1].into())?;
        let condition = uia.CreateOrCondition(&a, &b)?;
        let mut areas = Vec::new();
        for taskbar in taskbars() {
            let mut rect = RECT::default();
            if GetWindowRect(taskbar, &mut rect).is_err() {
                continue;
            }
            let Ok(root) = uia.ElementFromHandle(taskbar) else {
                continue;
            };
            let Ok(nodes) = root.FindAllBuildCache(TreeScope_Descendants, &condition, &cache)
            else {
                continue;
            };
            let mut tray: Option<RECT> = None;
            let mut clock = false;
            for i in 0..nodes.Length().unwrap_or(0).min(64) {
                let Ok(e) = nodes.GetElement(i) else {
                    continue;
                };
                let r = e.CachedBoundingRectangle().unwrap_or_default();
                if r.right <= r.left {
                    continue;
                }
                let class = e
                    .CachedClassName()
                    .map(|c| c.to_string())
                    .unwrap_or_default();
                clock |= class == CLOCK_CLASS;
                tray = Some(match tray {
                    None => r,
                    Some(t) => RECT {
                        left: t.left.min(r.left),
                        top: t.top.min(r.top),
                        right: t.right.max(r.right),
                        bottom: t.bottom.max(r.bottom),
                    },
                });
            }
            areas.push(Area {
                taskbar: taskbar.0 as isize,
                rect,
                tray,
                clock,
            });
        }
        Ok(areas)
    }
}

/// Where the clock goes over `area`, `w` pixels wide: beside the
/// notification area on the apps' side, the taskbar's height.
fn spot(area: &Area, w: i32) -> Option<RECT> {
    let tray = area.tray?;
    let r = area.rect;
    let tray_right = (tray.left + tray.right) / 2 > (r.left + r.right) / 2;
    let left = if tray_right {
        tray.left - w
    } else {
        tray.right
    };
    (left >= r.left && left + w <= r.right).then_some(RECT {
        left,
        top: r.top,
        right: left + w,
        bottom: r.bottom,
    })
}

/// Whether Windows' taskbar hides itself.
fn taskbar_hides_itself() -> bool {
    let mut data = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: `data` is a valid APPBARDATA with its size set.
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) };
    state & ABS_AUTOHIDE as usize != 0
}

/// Whether `rect` is on its screen (not slid away).
fn on_screen(taskbar: HWND, rect: &RECT) -> bool {
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain reads about a window and its monitor.
    unsafe {
        if !IsWindowVisible(taskbar).as_bool() {
            return false;
        }
        if !GetMonitorInfoW(
            MonitorFromWindow(taskbar, MONITOR_DEFAULTTONEAREST),
            &mut mi,
        )
        .as_bool()
        {
            return true;
        }
    }
    let m = mi.rcMonitor;
    rect.top >= m.top - 2 && rect.bottom <= m.bottom + 2
}

/// The surfaces follow what was read: one over each taskbar without
/// Windows' clock, made, moved or closed.
fn placed(ui: &Rc<Ui>, areas: &[Area]) -> Result<()> {
    if STATE.with(|s| s.borrow().ticks.is_none()) {
        return Ok(());
    }
    let primary = areas.first().is_some_and(|a| a.clock);
    STATE.with(|s| s.borrow_mut().windows_clock = primary);
    super::aesthetics_clock::shown_again();
    let hides = taskbar_hides_itself();
    let theme = super::bar::system_theme();
    let mut wanted: Vec<(isize, RECT, f32)> = Vec::new();
    for area in areas {
        let taskbar = HWND(area.taskbar as *mut _);
        if area.clock || hides || !on_screen(taskbar, &area.rect) {
            continue;
        }
        // SAFETY: a plain query on the taskbar's window.
        let scale = unsafe { GetDpiForWindow(taskbar) } as f32 / 96.0;
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let depth = (area.rect.bottom - area.rect.top) as f32 / scale;
        let cx = Context::new(ui, theme, super::direction(), scale)?;
        let w = super::clock::width(&cx, depth);
        STATE.with(|s| s.borrow_mut().width = Some(w));
        if let Some(rect) = spot(area, (w * scale).ceil() as i32) {
            wanted.push((area.taskbar, rect, depth));
        }
    }
    let old = STATE.with(|s| std::mem::take(&mut s.borrow_mut().surfaces));
    let mut kept = Vec::new();
    for s in old {
        match wanted.iter().position(|(t, ..)| *t == s.taskbar) {
            Some(i) if wanted[i].1 == s.rect && s.theme == theme => {
                wanted.remove(i);
                kept.push(s);
            }
            _ => s.window.close(),
        }
    }
    if !wanted.is_empty() {
        super::bar_full::hear();
    }
    for (taskbar, rect, depth) in wanted {
        match made(ui, taskbar, rect, depth, theme) {
            Ok(s) => kept.push(s),
            Err(e) => crate::log::error("clock", &e),
        }
    }
    STATE.with(|s| s.borrow_mut().surfaces = kept);
    covered();
    Ok(())
}

/// Hides the surfaces on a screen a window fills, shows the others.
pub(super) fn covered() {
    let filled = super::bar_full::filled();
    STATE.with(|s| {
        for s in &s.borrow().surfaces {
            let Some(hwnd) = s.window.hwnd() else {
                continue;
            };
            if super::bar_full::covers(hwnd.0 as isize, filled) {
                s.window.hide();
            } else {
                s.window.show(false);
                raise(hwnd);
            }
        }
    });
}

fn raise(hwnd: HWND) {
    // SAFETY: z-order of this thread's own window.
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

/// Another window came to the front: the surfaces stay over the taskbar,
/// or hide under a window filling their screen.
unsafe extern "system" fn foreground(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    tracker::came_to_front(hwnd.0 as isize);
    // It may come while VANTA is in one of its own calls to Windows.
    if let Some(ui) = Ui::current() {
        let _ = ui.after(Duration::ZERO, covered);
    }
}

fn hook() {
    // SAFETY: an out-of-context hook on this thread, which pumps messages;
    // undone in `stop`.
    let h = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if !h.is_invalid() {
        STATE.with(|s| s.borrow_mut().hook = Some(h));
    }
}

/// A surface over `taskbar` at `rect`, `depth` DIP deep.
fn made(
    ui: &Rc<Ui>,
    taskbar: isize,
    rect: RECT,
    depth: f32,
    theme: vanta_ui::tokens::Theme,
) -> Result<Surface> {
    let window = Window::bar(ui, rect, theme)?;
    window.set_title(crate::i18n::tr("VANTA clock"))?;
    window.use_host_backdrop();
    let hwnd = window.hwnd().map_or(0, |h| h.0 as isize);
    let slot: Rc<RefCell<Option<Face>>> = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        let size = window.size();
        let outer_left = {
            let screen = {
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                // SAFETY: plain reads about the taskbar's monitor.
                unsafe {
                    let _ = GetMonitorInfoW(
                        MonitorFromWindow(HWND(taskbar as *mut _), MONITOR_DEFAULTTONEAREST),
                        &mut mi,
                    );
                }
                mi.rcMonitor
            };
            (rect.left + rect.right) / 2 < (screen.left + screen.right) / 2
        };
        Rc::new(move |b| {
            let (cx, tips) = (Rc::clone(b.cx()), b.tips().clone());
            let face = Face::new(&cx, b.tree(), &tips, (size.0, depth), outer_left, hwnd)?;
            let page = b.page();
            b.tree().append(page, face.node());
            *slot.borrow_mut() = Some(face.clone());
            b.live(face);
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
    let face = slot
        .borrow()
        .clone()
        .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    let appbar = window.hwnd().and_then(|h| AppBar::register(h, APPBAR));
    window.on_message(APPBAR, |code, _| {
        if code == ABN_FULLSCREENAPP as usize {
            if let Some(ui) = Ui::current() {
                let _ = ui.after(std::time::Duration::ZERO, covered);
            }
        }
    });
    window.on_message(WM_DISPLAYCHANGE, |_, _| {
        if let Some(ui) = Ui::current() {
            read(&ui);
        }
    });
    // SAFETY: a static name; the same number every time.
    let restarted = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    if restarted != 0 {
        window.on_message(restarted, |_, _| {
            if let Some(ui) = Ui::current() {
                read(&ui);
            }
        });
    }
    Ok(Surface {
        taskbar,
        window,
        _view: view,
        face,
        _appbar: appbar,
        rect,
        theme,
    })
}

/// The clock on a surface (see the module). Cloning gives another handle.
#[derive(Clone)]
struct Face(Rc<FaceInner>);

struct FaceInner {
    cx: Rc<Context>,
    base: Base,
    tips: Tips,
    outer_left: bool,
    /// The surface's window: the flyout's key goes from it.
    window: isize,
    parts: RefCell<Option<(Plate, Drawing, ContainerVisual)>>,
    /// Its glass plate, kept while it shows.
    glass: RefCell<Option<super::clock::Glass>>,
    shown: Cell<bool>,
}

impl Face {
    fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        tips: &Tips,
        size: (f32, f32),
        outer_left: bool,
        window: isize,
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(size.0, size.1))),
            Props::aligned(Align::Start, Align::Start),
        );
        tips.add(node, &super::clock::tooltip());
        Ok(Self(Rc::new(FaceInner {
            cx: Rc::clone(cx),
            base: Base::new(cx, node, radius::SM)?,
            tips: tips.clone(),
            outer_left,
            window,
            parts: RefCell::default(),
            glass: RefCell::default(),
            shown: Cell::new(false),
        })))
    }

    fn redraw(&self, turned: Option<&[String]>) -> Result<()> {
        let me = &self.0;
        me.tips.add(me.base.node, &super::clock::tooltip());
        let parts = me.parts.borrow();
        let Some((_, drawing, holder)) = parts.as_ref() else {
            return Ok(());
        };
        drawing.repaint()?;
        if let Some(from) = turned {
            let f = me.base.frame();
            super::clock::turn(&me.cx, holder, f.h, me.outer_left, from)?;
        }
        Ok(())
    }
}

impl Widget for Face {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let r = me.base.show(tree, scene)?;
        let root = &me.base.root;
        let plates = me.cx.ui.compositor().CreateContainerVisual()?;
        root.Children()?.InsertAtBottom(&plates)?;
        let hover = Plate::new(&me.cx, &plates, Look::new(radius::SM, CLEAR, None))?;
        let v = hover.visual();
        v.SetSize(Vector2 {
            X: r.w,
            Y: (r.h - 2.0 * HOVER_INSET).max(0.0),
        })?;
        v.SetOffset(Vector3 {
            X: 0.0,
            Y: HOVER_INSET,
            Z: 0.0,
        })?;
        let holder = me.cx.ui.compositor().CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&holder)?;
        let (cx, outer_left) = (Rc::clone(&me.cx), me.outer_left);
        let drawing = Drawing::new(
            &me.cx,
            &holder,
            (r.w, r.h),
            Box::new(move |dc, size| super::clock::paint(&cx, dc, size.Height, outer_left)),
        )?;
        *me.glass.borrow_mut() = super::clock::glass(
            &me.cx,
            &holder,
            r.h,
            outer_left,
            vanta_ui::glass::Backdrop::Host,
            drawing.visual(),
        )?;
        *me.parts.borrow_mut() = Some((hover, drawing, holder));
        me.shown.set(true);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let r = self.0.base.place(tree)?;
        if let Some((_, drawing, _)) = self.0.parts.borrow().as_ref() {
            drawing.resize(&self.0.cx, (r.w, r.h))?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut std::collections::HashMap<NodeId, Interactive>) {
        map.insert(
            self.0.base.node,
            Interactive {
                focusable: false,
                ..self.0.base.interactive()
            },
        );
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let node = match *event {
            Event::Hover(n, _)
            | Event::Pointer(n, _)
            | Event::Press(n, _)
            | Event::Down(n, _, _)
            | Event::Invoke(n, _)
            | Event::ContextMenu(Some(n), _) => n,
            _ => return Ok(false),
        };
        if node != me.base.node {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some((plate, ..)) = me.parts.borrow().as_ref() {
                plate.hover(on, true)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(..) => {
                flyouts::open(Panel::Notifications, me.window);
                Ok(true)
            }
            Event::ContextMenu(..) => {
                super::clock::edit();
                Ok(true)
            }
            Event::Down(..) => Ok(true),
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let name = super::clock::tooltip().replace('\n', ", ");
        out.push(Access::new(self.0.base.node, Role::Button, name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This screen's taskbar read as the free clock reads it, on a
    /// thread of its own: in the physical pixels the UI thread places the
    /// surfaces in (a thread's default, on a scaled screen, is not), the
    /// notification area inside it, room for the clock beside it. Reads
    /// only; nothing to read without Windows' taskbar.
    #[test]
    fn reads_this_screens_taskbar() {
        let Some(&taskbar) = taskbars().first() else {
            return;
        };
        let mut physical = RECT::default();
        // SAFETY: this thread's own awareness, then a plain query.
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            GetWindowRect(taskbar, &mut physical).unwrap();
        }
        let read = std::thread::spawn(areas).join().unwrap();
        let main = read.first().expect("Windows' taskbar");
        assert_eq!(main.rect, physical);
        let tray = main.tray.expect("its notification area");
        assert!(tray.left >= main.rect.left && tray.right <= main.rect.right);
        assert!(tray.top >= main.rect.top && tray.bottom <= main.rect.bottom);
        let at = spot(main, 120).expect("room beside it");
        assert!(at.right <= tray.left || at.left >= tray.right);
    }

    fn area(rect: (i32, i32), tray: (i32, i32)) -> Area {
        Area {
            taskbar: 1,
            rect: RECT {
                left: rect.0,
                top: 1020,
                right: rect.1,
                bottom: 1080,
            },
            tray: Some(RECT {
                left: tray.0,
                top: 1020,
                right: tray.1,
                bottom: 1080,
            }),
            clock: false,
        }
    }

    #[test]
    fn the_clock_goes_beside_the_notification_area_on_the_apps_side() {
        // The tray at the right: the clock left of it.
        let r = spot(&area((0, 1920), (1600, 1900)), 120).expect("room");
        assert_eq!((r.left, r.right), (1480, 1600));
        assert_eq!((r.top, r.bottom), (1020, 1080));
        // At the left (right-to-left Windows): right of it.
        let r = spot(&area((0, 1920), (20, 300)), 120).expect("room");
        assert_eq!((r.left, r.right), (300, 420));
    }

    #[test]
    fn no_clock_without_a_notification_area_or_room() {
        let mut a = area((0, 1920), (1600, 1900));
        a.tray = None;
        assert_eq!(spot(&a, 120), None);
        assert_eq!(spot(&area((0, 200), (100, 190)), 120), None);
    }
}
