//! Open windows and the apps they belong to.
//!
//! An app identifier is a shell name that can be opened and resolved to an icon
//! and display name: the lowercase executable path or, for packaged (Store) apps
//! and web apps that Windows lists on their own, `shell:AppsFolder\<AppUserModelID>`.
//!
//! A port of Muelle 0.1.34's `crates/muelle-shell/src/tracker.rs` (MIT),
//! with its tests. Muelle is a dock with a menu bar along the top of the
//! screen; the parts for those (`keep_below`, `rect_before_minimize`'s
//! genie, `caption_button_at`) are kept as they are.

// `allow(unsafe_code)`: windows, processes and their properties are read
// through Win32 and COM calls with no safe wrapper.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::collections::HashMap;

use windows::{
    core::{w, BOOL, HSTRING, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, UNICODE_STRING, WPARAM},
        Graphics::{
            Dwm::{
                DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
                DWM_CLOAKED_SHELL,
            },
            Gdi::ClientToScreen,
        },
        Storage::{
            EnhancedStorage::PKEY_AppUserModel_ID, FileSystem::QueryDosDeviceW,
            Packaging::Appx::GetApplicationUserModelId,
        },
        System::Threading::{
            GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::{
            Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            WindowsAndMessaging::{
                EnumWindows, FindWindowExW, GetClassNameW, GetClientRect, GetForegroundWindow,
                GetWindow, GetWindowLongW, GetWindowPlacement, GetWindowRect, GetWindowTextLengthW,
                GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
                IsZoomed, PostMessageW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, GW_OWNER,
                SM_CXPADDEDBORDER, SM_CXSIZEFRAME, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOOWNERZORDER, SWP_NOSIZE, WINDOWPLACEMENT, WM_CLOSE, WPF_RESTORETOMAXIMIZED,
                WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_MAXIMIZE, WS_THICKFRAME,
            },
        },
    },
};

pub const APPS_FOLDER: &str = "shell:AppsFolder\\";
const FRAME_HOST_CLASS: &str = "ApplicationFrameWindow";
/// The window class of a UWP or shell surface outside an app frame.
const CORE_WINDOW_CLASS: &str = "Windows.UI.Core.CoreWindow";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackedWindow {
    pub hwnd: isize,
    pub app_id: String,
    pub minimized: bool,
}

#[must_use]
pub fn normalize_id(id: &str) -> String {
    // Shortcuts kept as pins (see `pins::shortcut_id`) keep their case: the
    // shell shows their file name as the label.
    if id.starts_with(APPS_FOLDER) || is_shortcut(id) || crate::browser_profiles::is_profile(id) {
        id.to_owned()
    } else {
        id.to_lowercase()
    }
}

/// Lists app windows and tracks which app each window belongs to.
///
/// Identifying a window's app requires opening its process or querying shell
/// properties, which makes each lookup expensive. The cache limits this to once
/// per window, when it appears.
#[derive(Debug, Default)]
pub struct WindowTracker {
    app_ids: HashMap<isize, String>,
}

impl WindowTracker {
    /// Recheck browser identity on focus, including apps that publish it late.
    /// Existing icon workers resolve appearance; no new process scan or polling.
    pub fn refresh_browser(&mut self, hwnd: isize) -> bool {
        let program = self.app_ids.get(&hwnd).and_then(|id| {
            crate::browser_profiles::program(id).or_else(|| {
                // Firefox names a private window as such once it is shown
                // (Muelle's #72): first seen as Firefox, it moves to its own
                // icon.
                crate::browser_profiles::is_gecko(id)
                    .then_some(std::borrow::Cow::Borrowed(id.as_str()))
            })
        });
        let Some(id) =
            program.and_then(|program| focused_browser_identity(HWND(hwnd as *mut _), &program))
        else {
            return false;
        };
        if self.app_ids.get(&hwnd) == Some(&id) {
            return false;
        }
        self.app_ids.insert(hwnd, id);
        true
    }

    #[cfg(test)]
    pub(crate) fn ids(&mut self) -> &mut HashMap<isize, String> {
        &mut self.app_ids
    }

    pub fn list(&mut self) -> Vec<TrackedWindow> {
        self.list_with_workspaces(false)
    }

    /// Optionally includes shell-cloaked windows on other Windows/tiling-WM
    /// workspaces. App-cloaked and inherited-cloak windows remain excluded.
    pub fn list_with_workspaces(&mut self, show_other_workspaces: bool) -> Vec<TrackedWindow> {
        unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
            // SAFETY: `list` points to the Vec passed by `list` and remains
            // alive for the entire synchronous enumeration.
            unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
            true.into()
        }

        let mut all: Vec<HWND> = Vec::new();
        // SAFETY: The Vec pointer remains valid until EnumWindows returns.
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&raw mut all as isize));
        }

        let windows: Vec<TrackedWindow> = all
            .into_iter()
            .filter(|&hwnd| is_app_window(hwnd, show_other_workspaces))
            .filter_map(|hwnd| {
                let key = hwnd.0 as isize;
                let app_id = match self.app_ids.get(&key) {
                    Some(id) => id.clone(),
                    // The newly created UWP app has not declared an identifier
                    // yet; do not cache it so the lookup can be retried.
                    None => {
                        let id = app_id(hwnd)?;
                        self.app_ids.insert(key, id.clone());
                        id
                    }
                };
                Some(TrackedWindow {
                    hwnd: key,
                    app_id,
                    // SAFETY: Read-only query on a listed window.
                    minimized: unsafe { IsIconic(hwnd).as_bool() },
                })
            })
            .collect();

        // Remove closed windows because Windows reuses their handles.
        self.app_ids
            .retain(|hwnd, _| windows.iter().any(|window| window.hwnd == *hwnd));
        windows
    }
}

#[must_use]
pub fn title(hwnd: isize) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: The buffer remains alive during the call, which returns the number of characters written.
    let len = unsafe { GetWindowTextW(HWND(hwnd as *mut _), &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

/// Restored-state rectangle of a window, also valid while it is minimized.
/// Workspace coordinates match screen coordinates here: the work area starts at
/// the screen's top-left corner because Muelle's dock reserves only the bottom edge.
#[must_use]
pub fn normal_rect(hwnd: isize) -> Option<RECT> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: The structure has its size initialized and lives for the call.
    unsafe { GetWindowPlacement(HWND(hwnd as *mut _), &mut placement) }.ok()?;
    // Placement uses workspace coordinates, whose origin is the top-left
    // corner of the work area: below the menu bar when it is shown.
    let (dx, dy) = primary_work_origin();
    let local = placement.rcNormalPosition;
    let rect = RECT {
        left: local.left + dx,
        top: local.top + dy,
        right: local.right + dx,
        bottom: local.bottom + dy,
    };
    (rect.right > rect.left && rect.bottom > rect.top).then_some(rect)
}

/// How far the primary monitor's work area starts from its top-left corner
/// (Muelle's `system::primary_monitor`, its work area less its screen).
fn primary_work_origin() -> (i32, i32) {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: The origin is on the primary monitor; `info` is ours, its size set.
    let known = unsafe {
        GetMonitorInfoW(
            MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
            &mut info,
        )
    };
    if known.as_bool() {
        (
            info.rcWork.left - info.rcMonitor.left,
            info.rcWork.top - info.rcMonitor.top,
        )
    } else {
        (0, 0)
    }
}

/// Where a window is on screen now, and whether it is maximized; `None`
/// while it is minimized. Taken whenever Muelle's dock looks at its windows, so a
/// minimize knows where a snapped window was: Windows keeps a snapped
/// window's pre-snap rectangle as its "normal" one.
#[must_use]
pub fn screen_rect(hwnd: isize) -> Option<(RECT, bool)> {
    let window = HWND(hwnd as *mut _);
    // SAFETY: Read-only queries on a window handle.
    unsafe {
        if IsIconic(window).as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(window, &mut rect).ok()?;
        Some((rect, IsZoomed(window).as_bool()))
    }
}

/// The part of a window that shows on screen: its frame without the
/// invisible resize borders Windows 10 and 11 put around it (some 7 px on
/// each side but the top at 100 %), which `screen_rect` includes. `None`
/// while it is minimized.
#[must_use]
pub fn visible_rect(hwnd: isize) -> Option<RECT> {
    let window = HWND(hwnd as *mut _);
    let (whole, _) = screen_rect(hwnd)?;
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid output of the attribute's size.
    let framed = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut rect).cast(),
            size_of::<RECT>() as u32,
        )
    };
    Some(if framed.is_ok() { rect } else { whole })
}

/// Whether the program `app_id` (an executable path, as `normalize_id`
/// writes it) has a process running, windows or not: an app that lives in
/// the notification area, such as Rainmeter. Packaged apps are not looked
/// up: always `false`.
///
/// One process snapshot; only processes with the same file name are opened.
#[must_use]
pub fn is_running(app_id: &str) -> bool {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    if app_id.starts_with(APPS_FOLDER) {
        return false;
    }
    let Some(name) = std::path::Path::new(app_id)
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_lowercase)
    else {
        return false;
    };
    // SAFETY: The snapshot is closed below; `entry` has its size set and
    // belongs to it.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more && !found {
            let len = entry
                .szExeFile
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase() == name {
                found = process_image(entry.th32ProcessID)
                    .is_some_and(|image| normalize_id(&image) == app_id);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

/// The executable a process runs, if it can be queried.
#[must_use]
pub fn process_image(pid: u32) -> Option<String> {
    // SAFETY: The handle is closed before returning; the buffer has the
    // declared length.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(process);
        read.then(|| String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

/// How far a window's top edge (`visible`) must drop for its title bar to
/// clear `strip`, the screen strip the menu bar keeps for itself; `None` when
/// it is not under it.
fn drop_below(visible: RECT, strip: RECT) -> Option<i32> {
    let under = visible.top < strip.bottom
        && visible.bottom > strip.top
        && visible.left < strip.right
        && visible.right > strip.left;
    under.then_some(strip.bottom - visible.top)
}

/// Moves a window whose title bar sits under the menu bar's `strip` to just
/// below it, as macOS keeps windows under its menu bar. The bar's reservation
/// only places maximized windows and those Windows positions itself: an app
/// may still open one at the very top of the screen, such as Firefox popups
/// from `window.open()`, and the bar, always on top, then hid its title bar
/// and caption buttons (Muelle's issue #53).
///
/// Leaves alone maximized and minimized windows, windows without a title bar
/// (full screen, borderless, popups of menus), and a window the user is
/// still dragging: it moves once they let go.
pub fn keep_below(hwnd: isize, strip: RECT) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetGUIThreadInfo, GUITHREADINFO, GUI_INMOVESIZE, SWP_NOZORDER, WS_CAPTION, WS_CHILD,
    };
    let window = HWND(hwnd as *mut _);
    // SAFETY: Read-only queries on a window handle; on a window that is gone
    // they fail and nothing moves.
    unsafe {
        if !IsWindowVisible(window).as_bool()
            || IsIconic(window).as_bool()
            || IsZoomed(window).as_bool()
            || is_cloaked(window)
        {
            return;
        }
        let style = GetWindowLongW(window, GWL_STYLE) as u32;
        if style & WS_CAPTION.0 != WS_CAPTION.0 || style & WS_CHILD.0 != 0 {
            return;
        }
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let thread = GetWindowThreadProcessId(window, None);
        if GetGUIThreadInfo(thread, &mut gui).is_ok() && gui.flags.contains(GUI_INMOVESIZE) {
            return;
        }
    }
    let Some(visible) = visible_rect(hwnd) else {
        return;
    };
    let (Some(drop), Some((whole, _))) = (drop_below(visible, strip), screen_rect(hwnd)) else {
        return;
    };
    // SAFETY: Moves another app's window without activating it or changing
    // its size or z-order; asynchronous, so a hung app cannot block the bar.
    unsafe {
        let _ = SetWindowPos(
            window,
            None,
            whole.left,
            whole.top + drop,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// Where a window that has just started minimizing was on screen, which by
/// then it no longer says itself: it is already at -32000.
///
/// Returns the whole window, invisible resize borders included (where its
/// live thumbnail goes), and the part that was visible on screen (what the
/// genie copies and flies). `last_seen` is the [`screen_rect`] taken while
/// it was not maximized, if any.
///
/// A maximized window fills its monitor's work area, plus its borders: its
/// "normal" rectangle is the smaller one it returns to when un-maximized,
/// and flying from it made the genie jump first.
#[must_use]
pub fn rect_before_minimize(hwnd: isize, last_seen: Option<RECT>) -> Option<(RECT, RECT)> {
    use windows::Win32::{
        Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        },
        UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
    };
    let window = HWND(hwnd as *mut _);
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: The structure has its size initialized and lives for the call.
    unsafe { GetWindowPlacement(window, &mut placement) }.ok()?;
    if placement.flags.0 & WPF_RESTORETOMAXIMIZED.0 == 0 {
        let rect = last_seen.or_else(|| normal_rect(hwnd))?;
        return Some((rect, rect));
    }
    // SAFETY: Read-only monitor, DPI and style queries.
    unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let work = info.rcWork;
        // Windows maximizes a resizable window with its borders past the
        // work area's edges, so that only the window itself shows.
        let resizable = GetWindowLongW(window, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0;
        let border = if resizable {
            let dpi = GetDpiForWindow(window);
            GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
        } else {
            0
        };
        let whole = RECT {
            left: work.left - border,
            top: work.top - border,
            right: work.right + border,
            bottom: work.bottom + border,
        };
        Some((whole, work))
    }
}

/// The same of a window that is still there: the whole window, and the
/// most of it that can show.
#[must_use]
pub fn rect_now(hwnd: isize) -> Option<(RECT, RECT)> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let (whole, zoomed) = screen_rect(hwnd)?;
    if !zoomed {
        return Some((whole, whole));
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Read-only monitor queries; `info` has its size set.
    let known = unsafe {
        let monitor = MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    known.then_some((whole, info.rcWork))
}

#[must_use]
pub fn foreground_window() -> isize {
    // SAFETY: Read-only query.
    unsafe { GetForegroundWindow().0 as isize }
}

thread_local! {
    /// What this thread knows of the window in front.
    static FRONT: Cell<Front> = const { Cell::new(Front { last: 0, coming: 0 }) };
}

/// The window in front as last known (0: not yet), and the one that Windows
/// said comes there while it still names that one (0: none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Front {
    last: isize,
    coming: isize,
}

impl Front {
    /// Windows said that `hwnd` came to the front, and names `named`.
    fn told(self, hwnd: isize, named: isize) -> Self {
        // Another one than both: this was said of an earlier change, and
        // what is said of the last is still to be heard.
        let waits = named != hwnd && (self.last == 0 || named == self.last);
        Self {
            last: named,
            coming: if waits { hwnd } else { 0 },
        }
    }

    /// The window in front when Windows names `named`; `there`: whether a
    /// window still is one.
    fn window(self, named: isize, there: impl Fn(isize) -> bool) -> (isize, Self) {
        if self.coming != 0 && named == self.last && there(self.coming) {
            (self.coming, self)
        } else {
            let known = Self {
                last: named,
                coming: 0,
            };
            (named, known)
        }
    }
}

/// Windows said that `hwnd` came to the front (`EVENT_SYSTEM_FOREGROUND`,
/// on this thread): from now on [`front`] is that window. Windows may go on
/// naming the one that was in front until the program itself takes its
/// place, which one that is starting does late, and it says no more then:
/// the bar stayed over a game that opened over the whole screen.
pub fn came_to_front(hwnd: isize) {
    FRONT.with(|f| f.set(f.get().told(hwnd, foreground_window())));
}

/// The window in front: the one Windows names, or the one it said comes
/// there while it still names the one before ([`came_to_front`]).
#[must_use]
pub fn front() -> isize {
    // SAFETY: Read-only query; a window that is gone is none.
    let there = |hwnd: isize| unsafe { IsWindow(Some(HWND(hwnd as *mut _))) }.as_bool();
    FRONT.with(|f| {
        let (hwnd, known) = f.get().window(foreground_window(), there);
        f.set(known);
        hwnd
    })
}

/// Gives `hwnd` Windows' own transitions (minimise, restore, open, close)
/// or takes them away (`DWMWA_TRANSITIONS_FORCEDISABLED`, which works on
/// another process's window). Windows starts its minimise animation before
/// anyone hears of the minimise, so a window that minimises with the bar's
/// effect has them off beforehand (Muelle 0.1.34's
/// `set_window_transitions`, MIT).
pub fn set_transitions(hwnd: isize, enabled: bool) {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
    let disabled = BOOL::from(!enabled);
    // SAFETY: The value outlives the call; a window that has closed makes
    // it fail harmlessly.
    unsafe {
        let _ = DwmSetWindowAttribute(
            HWND(hwnd as *mut _),
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const disabled).cast(),
            size_of::<BOOL>() as u32,
        );
    }
}

/// Gives every top-level window its transitions back: after VANTA ended
/// while the bar's minimise effect had them off (its guard).
pub fn give_all_transitions_back() {
    unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> BOOL {
        set_transitions(hwnd.0 as isize, true);
        true.into()
    }
    // SAFETY: The callback only sets an attribute on each window.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(0));
    }
}

/// Whether Windows animates windows when they minimise and maximise
/// (Windows' "Animate windows when minimizing and maximizing",
/// `SPI_GETANIMATION`).
#[must_use]
pub fn min_animate() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, ANIMATIONINFO, SPI_GETANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut info = ANIMATIONINFO {
        cbSize: size_of::<ANIMATIONINFO>() as u32,
        iMinAnimate: 0,
    };
    // SAFETY: `info` has its size set and lives for the call.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETANIMATION,
            info.cbSize,
            Some((&raw mut info).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && info.iMinAnimate != 0
}

/// Recovers from a maximized Edge or Brave window covering the selected app
/// after focus has already moved away from the browser.
pub fn recover_browser_z_order(windows: &[TrackedWindow], foreground: isize) {
    recover_browser_z_order_with(windows, foreground, foreground_window);
}

fn recover_browser_z_order_with(
    windows: &[TrackedWindow],
    foreground: isize,
    read_foreground: impl Fn() -> isize,
) {
    let Some(active) = windows.iter().find(|window| window.hwnd == foreground) else {
        return;
    };
    let topmost = |hwnd: isize| {
        // SAFETY: Read-only query. Closed windows fail the geometry check.
        unsafe { GetWindowLongW(HWND(hwnd as *mut _), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
    };
    let Some((active_rect, _)) = screen_rect(foreground).filter(|_| !topmost(foreground)) else {
        return;
    };
    for window in windows {
        let browser = window.hwnd;
        if window.app_id == active.app_id
            || is_cloaked(HWND(browser as *mut _))
            || !crate::browser_profiles::program(&window.app_id).is_some_and(|program| {
                program.ends_with("\\msedge.exe") || program.ends_with("\\brave.exe")
            })
            || !topmost(browser)
        {
            continue;
        }
        let hwnd = HWND(browser as *mut _);
        // SAFETY: These queries only inspect the tracked browser window.
        let unowned = unsafe { GetWindow(hwnd, GW_OWNER).is_err() };
        let Some((browser_rect, true)) = screen_rect(browser).filter(|_| unowned) else {
            continue;
        };
        if !covers(browser_rect, active_rect) {
            continue;
        }

        // Place it below the last covered peer too, so a split terminal
        // group does not end up with just the focused half visible.
        let after = windows
            .iter()
            .rev()
            .filter(|peer| peer.app_id == active.app_id && !topmost(peer.hwnd))
            .find(|peer| screen_rect(peer.hwnd).is_some_and(|(rect, _)| covers(browser_rect, rect)))
            .map_or(foreground, |peer| peer.hwnd);
        if read_foreground() != foreground {
            return;
        }
        if topmost(after) || !topmost(browser) {
            continue;
        }
        // A position after a normal window also clears the topmost flag.
        // SAFETY: Queues position changes without moving, sizing or activating either window.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND(after as *mut _)),
                0,
                0,
                0,
                0,
                SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
            );
        }
    }
}

/// Returns `true` if the foreground window covers the entire `screen`
/// (for example, video, presentation, or game). The desktop does not count,
/// and neither does a normally maximized window: its content still starts
/// below the title bar. Custom-frame apps may retain maximize/resize style
/// bits in full screen, so measure their content instead of those styles.
#[must_use]
pub fn foreground_is_fullscreen(screen: RECT) -> bool {
    // SAFETY: Read-only queries on the foreground window.
    unsafe {
        let hwnd = HWND(front() as *mut _);
        if hwnd.is_invalid() || is_desktop(hwnd) || is_task_switcher(hwnd) {
            return false;
        }
        // A window that is not on screen covers nothing. Right after signing
        // in, the foreground is often a shell host (Start, Search, the text
        // input host) whose screen-sized window is hidden or cloaked; taken
        // for a full-screen app, it kept Muelle's dock and menu bar hidden.
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || is_cloaked(hwnd) {
            return false;
        }
        if is_ours(hwnd) {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        // The same hosts also keep a screen-sized surface on screen while
        // Explorer is still starting, before the shell cloaks it: Muelle's dock
        // hid for 12 s after sign-in behind an empty CoreWindow. They are
        // never an app the user plays or watches full screen.
        if process_image(pid).is_some_and(|image| is_shell_overlay_host(&image)) {
            return false;
        }
        fullscreen_owner_chain(hwnd, screen)
    }
}

/// Windows' own overlay hosts: input panels, Start, Search, the shell's
/// flyouts. Not the lock screen, which really covers the desktop.
fn is_shell_overlay_host(image: &str) -> bool {
    const HOSTS: [&str; 5] = [
        "TextInputHost.exe",
        "ShellExperienceHost.exe",
        "StartMenuExperienceHost.exe",
        "SearchHost.exe",
        "ShellHost.exe",
    ];
    let name = image.rsplit(['\\', '/']).next().unwrap_or(image);
    // Only Windows' copies: an app cannot borrow the name from elsewhere.
    let system = image
        .get(..11)
        .is_some_and(|root| root.eq_ignore_ascii_case(r"C:\Windows\"));
    system && HOSTS.iter().any(|host| name.eq_ignore_ascii_case(host))
}

fn fullscreen_owner_chain(mut hwnd: HWND, screen: RECT) -> bool {
    // A player's floating playback controls can take focus while their owner
    // stays full screen. Follow only that owner chain, never unrelated windows.
    // SAFETY: Read-only queries; bound traversal even if a window changes owners.
    unsafe {
        for _ in 0..16 {
            if IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && !is_cloaked(hwnd)
                && fills_screen(hwnd, screen)
            {
                return true;
            }
            let Ok(owner) = GetWindow(hwnd, GW_OWNER) else {
                break;
            };
            if owner.is_invalid() {
                break;
            }
            hwnd = owner;
        }
    }
    false
}

fn fills_screen(hwnd: HWND, screen: RECT) -> bool {
    // SAFETY: Read-only queries with stack outputs; none sends a synchronous
    // message to the app, so a hung player cannot block the bar here.
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() || !covers(rect, screen) {
            return false;
        }
        // Browsers can draw their title bar inside the client area. When
        // normally maximized they still overflow the screen by the invisible
        // resize border; full-screen content fits the monitor itself.
        if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_MAXIMIZE.0 != 0 && rect != screen {
            return false;
        }
        if GetClientRect(hwnd, &mut rect).is_err() {
            return false;
        }
        let mut top_left = POINT {
            x: rect.left,
            y: rect.top,
        };
        let mut bottom_right = POINT {
            x: rect.right,
            y: rect.bottom,
        };
        ClientToScreen(hwnd, &mut top_left).as_bool()
            && ClientToScreen(hwnd, &mut bottom_right).as_bool()
            && covers(
                RECT {
                    left: top_left.x,
                    top: top_left.y,
                    right: bottom_right.x,
                    bottom: bottom_right.y,
                },
                screen,
            )
    }
}

/// `true` if `point` is on the minimize, maximize or close button of the
/// window under it. `screen` is the monitor the point is on.
pub fn caption_button_at(point: POINT, screen: RECT) -> bool {
    use windows::Win32::{
        Foundation::WPARAM,
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CAPTION_BUTTON_BOUNDS},
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                GetAncestor, GetWindowRect, SendMessageTimeoutW, WindowFromPoint, GA_ROOT,
                SMTO_ABORTIFHUNG, WM_NCHITTEST,
            },
        },
    };
    const HTMINBUTTON: usize = 8;
    const HTMAXBUTTON: usize = 9;
    const HTCLOSE: usize = 20;
    const HTHELP: usize = 21;
    /// Windows' caption buttons are 46 logical pixels wide, three of them.
    const BUTTONS_WIDTH: i32 = 3 * 46;
    // SAFETY: Read-only queries; the message has a short timeout and is
    // abandoned if the window does not answer.
    unsafe {
        let window = GetAncestor(WindowFromPoint(point), GA_ROOT);
        let mut frame = RECT::default();
        if window.is_invalid() || is_desktop(window) || GetWindowRect(window, &mut frame).is_err() {
            return false;
        }
        // A maximized window's frame overflows the screen by its border, so
        // its buttons reach the screen edge: the corner pixel is "close".
        let visible_right = frame.right.min(screen.right);
        let (x, y) = (point.x - frame.left, point.y - frame.top);

        // The buttons DWM draws for standard title bars.
        let mut buttons = RECT::default();
        if DwmGetWindowAttribute(
            window,
            DWMWA_CAPTION_BUTTON_BOUNDS,
            (&raw mut buttons).cast(),
            size_of::<RECT>() as u32,
        )
        .is_ok()
            && buttons.right > buttons.left
        {
            let right = buttons.right.min(visible_right - frame.left);
            if x >= buttons.left && x <= right && y < buttons.bottom.max(1) {
                return true;
            }
        }
        // Apps that draw their own title bar (browsers, Office) answer with
        // the same hit-test codes, which Windows needs for Snap layouts.
        let position = ((point.y as u32 & 0xFFFF) << 16 | (point.x as u32 & 0xFFFF)) as isize;
        let mut hit = 0usize;
        let answered = SendMessageTimeoutW(
            window,
            WM_NCHITTEST,
            WPARAM(0),
            LPARAM(position),
            SMTO_ABORTIFHUNG,
            50,
            Some(&mut hit),
        );
        if answered.0 != 0 && matches!(hit, HTMINBUTTON | HTMAXBUTTON | HTCLOSE | HTHELP) {
            return true;
        }
        // Some draw them in web content and answer "client area" (Electron
        // apps). Every Windows app keeps them in the top-right corner, so a
        // window touching the top edge keeps that corner free of the bar.
        let width = BUTTONS_WIDTH * GetDpiForWindow(window).max(96) as i32 / 96;
        frame.top >= screen.top - 16 && point.x >= visible_right - width
    }
}

/// The Alt+Tab switcher (and, on Windows 11, Task View and Snap Assist,
/// which share its window class). It covers the screen but is not a
/// full-screen app.
pub fn is_task_switcher(hwnd: HWND) -> bool {
    matches!(
        class_name(hwnd).as_str(),
        "XamlExplorerHostIslandWindow" | "MultitaskingViewFrame"
    )
}

/// A window that is briefly in front while Windows switches between two
/// others (Alt+Tab passes through it), never the user's choice.
pub fn is_switch_transient(hwnd: HWND) -> bool {
    is_task_switcher(hwnd) || class_name(hwnd) == "ForegroundStaging"
}

/// The task switcher in front: `Some(true)` once on screen, `Some(false)`
/// while it is still appearing (it comes to the front some 50 ms before it
/// shows) or after it closed, `None` when another window is in front.
pub fn task_switcher_state() -> Option<bool> {
    // SAFETY: Read-only queries on the foreground window.
    unsafe {
        let front = GetForegroundWindow();
        is_task_switcher(front).then(|| IsWindowVisible(front).as_bool())
    }
}

/// Hidden by the system although "visible": on another virtual desktop, or
/// a suspended Store app.
pub(crate) fn is_cloaked(hwnd: HWND) -> bool {
    cloak_state(hwnd) != 0
}

pub(crate) fn cloak_state(hwnd: HWND) -> u32 {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is a valid 4-byte output.
    unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
    }
    cloaked
}

fn workspace_cloak_allowed(cloaked: u32, show_other_workspaces: bool) -> bool {
    // Do not expose suspended Store apps or owner-cloaked helper windows,
    // including mixed flags. Windows desktops and tiling WMs share SHELL.
    cloaked == 0 || (show_other_workspaces && cloaked == DWM_CLOAKED_SHELL)
}

/// Whether `hwnd` is a top-level `ApplicationFrameWindow` currently hosting a
/// live UWP `CoreWindow` child. When Windows closes, suspends, or prelaunches
/// a UWP/Store app (Settings, Calculator, Store, Photos, etc.), it detaches or
/// hides the `CoreWindow` while leaving both the empty frame and the detached
/// `CoreWindow` cloaked with `DWM_CLOAKED_SHELL`.
fn has_hosted_core_window(hwnd: HWND) -> bool {
    // SAFETY: Read-only child lookup and visibility query; destroyed handles fail harmlessly.
    unsafe {
        FindWindowExW(Some(hwnd), None, w!("Windows.UI.Core.CoreWindow"), None)
            .is_ok_and(|child| !child.is_invalid() && IsWindowVisible(child).as_bool())
    }
}

fn is_shell_ghost_window(class: &str, cloaked: u32, has_core_child: bool) -> bool {
    // On desktop Windows, live UWP apps are always hosted inside an
    // ApplicationFrameWindow. A top-level CoreWindow is either a Windows shell
    // overlay host (Start, Search, TextInputHost, LockApp, Widgets, Muelle's issue #125)
    // or a detached/closed UWP app surface.
    if class == CORE_WINDOW_CLASS {
        return true;
    }
    // A cloaked ApplicationFrameWindow without a visible hosted CoreWindow is a
    // closed, suspended, or prelaunched UWP app rather than a live window on
    // another virtual desktop or tiling-WM workspace.
    class == FRAME_HOST_CLASS && cloaked != 0 && !has_core_child
}

/// The desktop itself, with its icons on the wallpaper. Unlike
/// [`is_desktop`], not the hidden taskbar, which takes the focus while its
/// notification area flyout is open.
pub fn is_wallpaper(hwnd: HWND) -> bool {
    matches!(class_name(hwnd).as_str(), "Progman" | "WorkerW")
}

/// The desktop and the (hidden) taskbar: shell windows, not apps.
pub fn is_desktop(hwnd: HWND) -> bool {
    matches!(
        class_name(hwnd).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd"
    )
}

fn covers(window: RECT, screen: RECT) -> bool {
    window.left <= screen.left
        && window.top <= screen.top
        && window.right >= screen.right
        && window.bottom >= screen.bottom
}

/// Whether a window of this kind has a button on Windows' taskbar while it
/// shows: VANTA's own windows with a title bar do, its bar, its island and
/// its menus do not.
pub fn takes_a_button(hwnd: HWND) -> bool {
    // SAFETY: Read-only queries; calls on a destroyed `hwnd` have no effect.
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let has =
            |flag: windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE| style & flag.0 != 0;
        if has(WS_EX_TOOLWINDOW) {
            return false;
        }
        let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.is_invalid());
        !(owned || has(WS_EX_NOACTIVATE)) || has(WS_EX_APPWINDOW)
    }
}

/// Whether `hwnd` is a window of this program.
pub fn is_ours(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    // SAFETY: Read-only query; `pid` stays 0 for a destroyed `hwnd`.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

fn is_app_window(hwnd: HWND, show_other_workspaces: bool) -> bool {
    // SAFETY: Read-only queries; calls on a destroyed `hwnd` have no effect.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        // Without a title, only what has the frame of a program's window.
        if GetWindowTextLengthW(hwnd) == 0 {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let extended = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if style & WS_CAPTION.0 != WS_CAPTION.0 && extended & WS_EX_APPWINDOW.0 == 0 {
                return false;
            }
        }
        if !takes_a_button(hwnd) {
            return false;
        }
        let cloaked = cloak_state(hwnd);
        if !workspace_cloak_allowed(cloaked, show_other_workspaces) {
            return false;
        }
        let class = class_name(hwnd);
        let has_core_child =
            class == FRAME_HOST_CLASS && cloaked != 0 && has_hosted_core_window(hwnd);
        !is_shell_ghost_window(&class, cloaked, has_core_child)
    }
}

fn app_id(hwnd: HWND) -> Option<String> {
    if class_name(hwnd) == FRAME_HOST_CLASS {
        return window_aumid(hwnd).map(|aumid| format!("{APPS_FOLDER}{aumid}"));
    }

    // SAFETY: The process handle is closed before leaving the block, and the
    // buffers have the declared lengths.
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            // Another account's program, which this one may not open.
            return program_of(pid).map(|image| normalize_id(&image));
        };

        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let id = if GetApplicationUserModelId(process, &mut len, Some(PWSTR(buffer.as_mut_ptr())))
            .is_ok()
        {
            // `len` includes the null terminator.
            let aumid = String::from_utf16_lossy(&buffer[..len.saturating_sub(1) as usize]);
            Some(format!("{APPS_FOLDER}{aumid}"))
        } else {
            len = buffer.len() as u32;
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut len,
            )
            .ok()
            .map(|()| {
                let image = String::from_utf16_lossy(&buffer[..len as usize]);
                // A Control Panel item rundll32.exe runs is its own app.
                crate::control_panel::window_identity(process, &image)
                    .or_else(|| desktop_window_identity(hwnd, &image))
                    .unwrap_or_else(|| normalize_id(&image))
            })
        };
        let _ = CloseHandle(process);
        id
    }
}

/// The program process `pid` runs, asked without opening it.
pub(crate) fn program_of(pid: u32) -> Option<String> {
    /// `SYSTEM_PROCESS_ID_INFORMATION`.
    #[repr(C)]
    struct Asked {
        pid: usize,
        image: UNICODE_STRING,
    }
    const PROCESS_ID_INFORMATION: u32 = 88;
    #[link(name = "ntdll", kind = "raw-dylib")]
    extern "system" {
        fn NtQuerySystemInformation(
            class: u32,
            info: *mut std::ffi::c_void,
            len: u32,
            returned: *mut u32,
        ) -> i32;
    }
    let mut name = [0u16; 1024];
    let mut asked = Asked {
        pid: pid as usize,
        image: UNICODE_STRING {
            Length: 0,
            MaximumLength: std::mem::size_of_val(&name) as u16,
            Buffer: PWSTR(name.as_mut_ptr()),
        },
    };
    // SAFETY: the structure this class takes, with its size; the name's
    // buffer is as long as it says.
    let status = unsafe {
        NtQuerySystemInformation(
            PROCESS_ID_INFORMATION,
            (&raw mut asked).cast(),
            std::mem::size_of::<Asked>() as u32,
            std::ptr::null_mut(),
        )
    };
    if status < 0 {
        return None;
    }
    let long = usize::from(asked.image.Length) / 2;
    on_a_drive(&String::from_utf16_lossy(name.get(..long)?))
}

/// The kernel's name of a file (its volume, then its folders) as a path of a
/// drive.
fn on_a_drive(device: &str) -> Option<String> {
    ('A'..='Z').find_map(|letter| {
        let drive = format!("{letter}:");
        let name = HSTRING::from(&drive);
        let mut buffer = [0u16; 512];
        // SAFETY: a drive's name; the buffer is as long as it says.
        let long = unsafe { QueryDosDeviceW(&name, Some(&mut buffer)) } as usize;
        let end = buffer.get(..long)?.iter().position(|c| *c == 0)?;
        let rest = device.strip_prefix(&String::from_utf16_lossy(&buffer[..end]))?;
        rest.starts_with('\\').then(|| format!("{drive}{rest}"))
    })
}

fn desktop_window_identity(hwnd: HWND, program: &str) -> Option<String> {
    if let Some(id) = crate::browser_profiles::window_id(hwnd, program) {
        return Some(id);
    }
    declared_window_identity(hwnd, program)
}

fn focused_browser_identity(hwnd: HWND, program: &str) -> Option<String> {
    // Firefox private windows use their AUMID, not Chromium's app switches.
    if crate::browser_profiles::is_gecko(program) {
        return desktop_window_identity(hwnd, program);
    }
    crate::browser_profiles::window_id(hwnd, program).or_else(|| {
        crate::browser_profiles::window_web_app(hwnd)
            .then(|| declared_window_identity(hwnd, program))
            .flatten()
    })
}

fn declared_window_identity(hwnd: HWND, program: &str) -> Option<String> {
    // Hosts such as soffice.bin always use the window's app identity. EXE
    // hosts do so only for an app Windows registers separately from the host.
    window_aumid(hwnd)
        .filter(|aumid| !is_program(program) || crate::pins::is_separate_app(aumid, program))
        .map(|aumid| format!("{APPS_FOLDER}{aumid}"))
}

/// `true` for the path of a Windows shortcut (`.lnk`).
#[must_use]
pub fn is_shortcut(id: &str) -> bool {
    id.len() > 4
        && id
            .get(id.len() - 4..)
            .is_some_and(|extension| extension.eq_ignore_ascii_case(".lnk"))
}

/// `true` for the path of a program (`.exe`).
#[must_use]
pub fn is_program(path: &str) -> bool {
    path.len() > 4
        && path
            .get(path.len() - 4..)
            .is_some_and(|extension| extension.eq_ignore_ascii_case(".exe"))
}

/// The class and program of the window in front, to tell in the log what
/// was there.
pub fn foreground_class() -> String {
    // SAFETY: Reads the foreground window handle and its process id.
    let (hwnd, pid) = unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        (hwnd, pid)
    };
    let program = process_image(pid)
        .and_then(|image| image.rsplit(['\\', '/']).next().map(str::to_owned))
        .unwrap_or_default();
    format!("{} {program}", class_name(hwnd)).trim().to_owned()
}

pub(crate) fn class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    // SAFETY: The buffer remains alive during the call, which returns the number of characters written.
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

pub(crate) fn window_aumid(hwnd: HWND) -> Option<String> {
    // SAFETY: COM calls use pointers that remain valid for the duration of each call.
    let value = unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        store.GetValue(&PKEY_AppUserModel_ID).ok()?
    };
    let aumid = value.to_string();
    (!aumid.is_empty()).then_some(aumid)
}

/// Requests a window to close gracefully by posting `WM_CLOSE`.
/// Returns `true` if the message was successfully posted.
///
/// Never terminates the process; the application can prompt the user to save changes.
pub fn request_close_window(hwnd: isize) -> bool {
    let hwnd = HWND(hwnd as *mut _);
    // SAFETY: Read-only window validation and posting WM_CLOSE message.
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok()
    }
}

#[cfg(test)]
#[path = "tracker/browser_identity_tests.rs"]
mod browser_identity_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_program_is_found_by_its_full_path() -> std::io::Result<()> {
        let this = normalize_id(&std::env::current_exe()?.to_string_lossy());
        assert!(is_running(&this));
        // Same file name, another folder: not the same program.
        let elsewhere = format!(
            "c:\\no-such-folder\\{}",
            this.rsplit('\\').next().unwrap_or_default()
        );
        assert!(!is_running(&elsewhere));
        assert!(!is_running(
            "shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        ));
        Ok(())
    }

    /// Read-only: lists the desktop's windows as the bar does, with other
    /// workspaces shown, which also lets in what the shell only cloaks.
    #[test]
    #[ignore = "reads the live desktop's windows; needs Windows' input host running"]
    fn native_windows_own_input_host_is_never_an_app() {
        let listed = WindowTracker::default().list_with_workspaces(true);
        for window in listed {
            let mut pid = 0u32;
            // SAFETY: Read-only query; a closed window just leaves `pid` 0.
            unsafe { GetWindowThreadProcessId(HWND(window.hwnd as *mut _), Some(&mut pid)) };
            let image = process_image(pid).unwrap_or_default();
            assert!(!is_shell_overlay_host(&image), "listed {image}");
        }
    }

    /// VANTA's settings window had no button on VANTA's bar: minimised, it
    /// was gone. As on Windows' taskbar, a window of ours has one, and the
    /// bar, the island and the menus have none.
    #[test]
    fn our_own_windows_are_listed_as_windows_taskbar_shows_them() {
        use windows::core::w;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE,
            WINDOW_EX_STYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW,
        };
        let listed = |hwnd: HWND| {
            let all = WindowTracker::default().list_with_workspaces(true);
            all.iter().any(|w| w.hwnd == hwnd.0 as isize)
        };
        for (ex, shows) in [
            (WINDOW_EX_STYLE::default(), true),
            (WS_EX_TOOLWINDOW, false),
            (WS_EX_NOACTIVATE, false),
        ] {
            // SAFETY: a window of a class Windows has, off every screen,
            // never activated, destroyed below.
            unsafe {
                let hwnd = CreateWindowExW(
                    ex,
                    w!("STATIC"),
                    w!("vanta-shell test"),
                    WS_OVERLAPPEDWINDOW,
                    -20_000,
                    -20_000,
                    200,
                    100,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap();
                let hidden = listed(hwnd);
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let shown = listed(hwnd);
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = DestroyWindow(hwnd);
                assert!(!hidden, "{ex:?}");
                assert_eq!(shown, shows, "{ex:?}");
            }
        }
    }

    #[test]
    fn only_windows_under_the_menu_bar_drop_below_it() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let bar = rect(0, 0, 1920, 35);
        // A popup opened at the top of the screen (Muelle's issue #53).
        assert_eq!(drop_below(rect(300, 0, 900, 700), bar), Some(35));
        // Partly under it, or above the screen.
        assert_eq!(drop_below(rect(300, 20, 900, 700), bar), Some(15));
        assert_eq!(drop_below(rect(300, -40, 900, 700), bar), Some(75));
        // Already below the bar, touching it, or on another monitor.
        assert_eq!(drop_below(rect(300, 35, 900, 700), bar), None);
        assert_eq!(drop_below(rect(300, 200, 900, 700), bar), None);
        assert_eq!(drop_below(rect(2000, 0, 2600, 700), bar), None);
    }

    #[test]
    fn workspace_cloaking_is_opt_in_without_exposing_app_or_inherited_cloaks() {
        use windows::Win32::Graphics::Dwm::{DWM_CLOAKED_APP, DWM_CLOAKED_INHERITED};

        assert!(workspace_cloak_allowed(0, false));
        assert!(workspace_cloak_allowed(0, true));
        assert!(!workspace_cloak_allowed(DWM_CLOAKED_SHELL, false));
        assert!(workspace_cloak_allowed(DWM_CLOAKED_SHELL, true));
        for flags in [
            DWM_CLOAKED_APP,
            DWM_CLOAKED_INHERITED,
            DWM_CLOAKED_SHELL | DWM_CLOAKED_APP,
            DWM_CLOAKED_SHELL | DWM_CLOAKED_INHERITED,
            8,
        ] {
            assert!(!workspace_cloak_allowed(flags, false), "flags={flags}");
            assert!(!workspace_cloak_allowed(flags, true), "flags={flags}");
        }
    }

    #[test]
    fn uwp_ghost_windows_are_excluded_while_live_workspace_windows_remain() {
        // Detached/closed UWP CoreWindows and shell overlay hosts are never tracked.
        assert!(is_shell_ghost_window(CORE_WINDOW_CLASS, 0, false));
        assert!(is_shell_ghost_window(
            CORE_WINDOW_CLASS,
            DWM_CLOAKED_SHELL,
            false
        ));

        // Closed/suspended/prelaunched ApplicationFrameWindows lack a hosted CoreWindow.
        assert!(is_shell_ghost_window(
            FRAME_HOST_CLASS,
            DWM_CLOAKED_SHELL,
            false
        ));

        // Live UWP apps on another virtual desktop or tiling WM still host their CoreWindow.
        assert!(!is_shell_ghost_window(
            FRAME_HOST_CLASS,
            DWM_CLOAKED_SHELL,
            true
        ));
        // Uncloaked ApplicationFrameWindows stay tracked even while attaching.
        assert!(!is_shell_ghost_window(FRAME_HOST_CLASS, 0, false));

        // Regular Win32 / Electron / browser windows on other workspaces stay tracked.
        assert!(!is_shell_ghost_window(
            "Chrome_WidgetWin_1",
            DWM_CLOAKED_SHELL,
            false
        ));
    }

    #[test]
    fn fullscreen_geometry_should_follow_content_instead_of_maximized_style(
    ) -> windows::core::Result<()> {
        use windows::{
            core::w,
            Win32::{
                Foundation::LRESULT,
                System::LibraryLoader::GetModuleHandleW,
                UI::WindowsAndMessaging::{
                    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowLongW,
                    ShowWindow, UnregisterClassW, SWP_FRAMECHANGED, SW_SHOWNOACTIVATE,
                    WM_NCCALCSIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_POPUP,
                },
            },
        };

        // Qt and other custom-frame apps can retain resize/maximize styles
        // while returning the whole window as client area in full-screen mode.
        unsafe extern "system" fn frameless(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if msg == WM_NCCALCSIZE {
                LRESULT(0)
            } else {
                // SAFETY: Default handling for the test's own window.
                unsafe { DefWindowProcW(hwnd, msg, w, l) }
            }
        }
        struct Fixture(HWND);
        impl Drop for Fixture {
            fn drop(&mut self) {
                // SAFETY: The test's own window, destroyed once.
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let class = w!("VantaFullscreenGeometryTest");
        // Small virtual displays avoid Windows' maximum tracking-size limit
        // on test machines with smaller monitors or different DPI settings.
        const SCREEN: RECT = RECT {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        // The test's windows stay hidden, never taking focus from the user.
        // SAFETY: The test's own class and hidden windows, undone below.
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let registered = RegisterClassW(&WNDCLASSW {
                hInstance: instance.into(),
                lpszClassName: class,
                lpfnWndProc: Some(frameless),
                ..Default::default()
            });
            assert_ne!(registered, 0);
            let run = || -> windows::core::Result<()> {
                for screen in [
                    SCREEN,
                    RECT {
                        left: -800,
                        right: 0,
                        ..SCREEN
                    },
                ] {
                    for style in [WS_POPUP, WS_POPUP | WS_THICKFRAME | WS_MAXIMIZE] {
                        let window = Fixture(CreateWindowExW(
                            Default::default(),
                            class,
                            w!("Fullscreen fixture"),
                            style & !WS_MAXIMIZE,
                            screen.left,
                            screen.top,
                            800,
                            600,
                            None,
                            None,
                            Some(instance.into()),
                            None,
                        )?);
                        SetWindowPos(
                            window.0,
                            None,
                            screen.left,
                            screen.top,
                            800,
                            600,
                            SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                        )?;
                        // Preserve the requested full-screen geometry rather than
                        // letting Windows maximize it to this machine's work area.
                        SetWindowLongW(window.0, GWL_STYLE, style.0 as i32);
                        let mut actual = RECT::default();
                        let mut content = RECT::default();
                        let mut origin = POINT::default();
                        GetWindowRect(window.0, &mut actual)?;
                        GetClientRect(window.0, &mut content)?;
                        let _ = ClientToScreen(window.0, &mut origin);
                        assert!(
                            fills_screen(window.0, screen),
                            "full-screen content, style {style:?}, window {actual:?}, client {content:?}, origin {origin:?}, screen {screen:?}"
                        );
                        assert!(
                            !fills_screen(
                                window.0,
                                RECT {
                                    left: screen.right,
                                    right: screen.right + 800,
                                    ..screen
                                }
                            ),
                            "a different display must stay usable"
                        );
                        SetWindowLongW(window.0, GWL_STYLE, (style & !WS_MAXIMIZE).0 as i32);
                        SetWindowPos(
                            window.0,
                            None,
                            screen.left,
                            screen.top,
                            400,
                            300,
                            SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                        )?;
                        SetWindowLongW(window.0, GWL_STYLE, style.0 as i32);
                        assert!(
                            !fills_screen(window.0, screen),
                            "leaving full screen must restore the bar"
                        );
                        if style.0 & WS_MAXIMIZE.0 != 0 {
                            SetWindowLongW(window.0, GWL_STYLE, (style & !WS_MAXIMIZE).0 as i32);
                            SetWindowPos(
                                window.0,
                                None,
                                screen.left - 8,
                                screen.top - 8,
                                816,
                                616,
                                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                            )?;
                            SetWindowLongW(window.0, GWL_STYLE, style.0 as i32);
                            assert!(
                                !fills_screen(window.0, screen),
                                "a normally maximized custom-frame browser must keep the bar available"
                            );
                        }
                    }
                    let captioned = Fixture(CreateWindowExW(
                        Default::default(),
                        w!("STATIC"),
                        w!("Captioned fixture"),
                        WS_OVERLAPPEDWINDOW,
                        screen.left,
                        screen.top,
                        800,
                        600,
                        None,
                        None,
                        Some(instance.into()),
                        None,
                    )?);
                    assert!(
                        !fills_screen(captioned.0, screen),
                        "a captioned screen-sized window is not full screen"
                    );
                }
                // Off-screen, non-activating fixtures exercise actual Win32
                // ownership and visibility without covering the user's apps.
                let screen = RECT {
                    left: -16000,
                    top: -16000,
                    right: -15200,
                    bottom: -15400,
                };
                let owner = Fixture(CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    class,
                    w!("Fullscreen owner"),
                    WS_POPUP,
                    screen.left,
                    screen.top,
                    800,
                    600,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                )?);
                let controls = Fixture(CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    class,
                    w!("Playback controls"),
                    WS_POPUP,
                    screen.left,
                    screen.bottom - 50,
                    300,
                    50,
                    Some(owner.0),
                    None,
                    Some(instance.into()),
                    None,
                )?);
                let _ = ShowWindow(owner.0, SW_SHOWNOACTIVATE);
                let _ = ShowWindow(controls.0, SW_SHOWNOACTIVATE);
                assert!(
                    fullscreen_owner_chain(controls.0, screen),
                    "playback controls must preserve their owner's fullscreen state"
                );
                SetWindowPos(
                    owner.0,
                    None,
                    screen.left,
                    screen.top,
                    400,
                    300,
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )?;
                assert!(
                    !fullscreen_owner_chain(controls.0, screen),
                    "leaving fullscreen must clear the owned controls too"
                );
                Ok(())
            };
            let result = run();
            let _ = UnregisterClassW(class, Some(instance.into()));
            result
        }
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop; only moves test windows"]
    fn blocking_browser_should_move_behind_both_windows_of_the_selected_app(
    ) -> windows::core::Result<()> {
        use windows::{
            core::w,
            Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, SetWindowLongW, ShowWindow, GW_HWNDNEXT, HWND_TOP,
                SW_SHOWNOACTIVATE, WS_EX_TOPMOST, WS_POPUP,
            },
        };

        struct Fixture(HWND);
        impl Drop for Fixture {
            fn drop(&mut self) {
                // SAFETY: The test owns this window for its entire lifetime.
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        // SAFETY: The test's own windows, never activated.
        let create = |x, width, browser: bool| unsafe {
            let ex = if browser {
                WS_EX_NOACTIVATE | WS_EX_TOPMOST
            } else {
                WS_EX_NOACTIVATE
            };
            let window = Fixture(CreateWindowExW(
                ex,
                w!("STATIC"),
                w!("VANTA browser ordering test"),
                WS_POPUP,
                x,
                100,
                width,
                160,
                None,
                None,
                None,
                None,
            )?);
            let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
            if browser {
                // Mark the fixture maximized without activating it or moving
                // it out of the test's controlled geometry.
                SetWindowLongW(window.0, GWL_STYLE, (WS_POPUP | WS_MAXIMIZE).0 as i32);
            }
            windows::core::Result::Ok(window)
        };
        let left = create(100, 180, false)?;
        let right = create(280, 180, false)?;
        let browser = create(80, 400, true)?;
        let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        // SAFETY: Moves and reads only the test's own windows.
        unsafe {
            SetWindowPos(right.0, Some(HWND_TOP), 0, 0, 0, 0, flags)?;
            assert!(IsZoomed(browser.0).as_bool());
            assert!(GetWindowLongW(browser.0, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0);
        }
        let windows = [
            (&browser, "c:\\browser\\msedge.exe"),
            (&right, "terminal"),
            (&left, "terminal"),
        ]
        .map(|(window, id)| TrackedWindow {
            hwnd: window.0 .0 as isize,
            app_id: id.into(),
            minimized: false,
        });
        let foreground = right.0 .0 as isize;
        recover_browser_z_order_with(&windows, foreground, || left.0 .0 as isize);
        // SAFETY: Read-only query on the test's own window.
        assert!(unsafe { GetWindowLongW(browser.0, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 });
        recover_browser_z_order_with(&windows, foreground, || foreground);
        // SAFETY: Read-only query on the test's own window.
        assert_eq!(unsafe { GetWindow(left.0, GW_HWNDNEXT)? }, browser.0);
        assert_eq!(
            // SAFETY: Read-only query on the test's own window.
            unsafe { GetWindowLongW(browser.0, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 },
            0
        );
        Ok(())
    }

    const SCREEN: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    #[test]
    fn covers_should_accept_window_exactly_the_size_of_the_screen() {
        assert!(covers(SCREEN, SCREEN));
    }

    #[test]
    fn covers_should_reject_maximized_window_above_the_bar() {
        // A maximized window extends a few pixels beyond the sides and top, but
        // ends above the strip reserved by the bar.
        let maximized = RECT {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 985,
        };
        assert!(!covers(maximized, SCREEN));
    }

    #[test]
    fn normalize_id_should_lowercase_executable_paths() {
        assert_eq!(
            normalize_id("C:\\Windows\\Explorer.EXE"),
            "c:\\windows\\explorer.exe"
        );
    }

    #[test]
    fn is_program_should_accept_only_exe_files() {
        assert!(is_program(r"C:\Program Files\App\App.EXE"));
        assert!(!is_program(
            r"C:\Program Files\LibreOffice\program\soffice.bin"
        ));
        assert!(!is_program(".exe"));
        // A name ending inside a multi-byte character is no program, never a panic.
        assert!(!is_program(r"C:\app\x€ab"));
        assert!(is_shortcut(r"C:\Start Menu\App.LNK"));
        // Names whose fourth byte from the end is inside a letter.
        let names = ["\u{645}\u{644}\u{641}.py", "\u{635}\u{648}\u{631}2"];
        for name in names.into_iter().chain(["\u{56FE}\u{7247}", ".lnk", ""]) {
            assert!(!is_shortcut(name), "{name}");
        }
    }

    #[test]
    fn a_program_is_known_without_opening_its_process() {
        let own = std::env::current_exe().unwrap();
        let read = program_of(std::process::id()).unwrap();
        assert!(read.eq_ignore_ascii_case(&own.to_string_lossy()), "{read}");
        assert_eq!(program_of(u32::MAX - 3), None);
    }

    #[test]
    fn a_window_that_comes_to_the_front_is_there_before_windows_names_it() {
        let (taskbar, game, other) = (1, 2, 3);
        let known = Front {
            last: taskbar,
            coming: 0,
        };
        // A game that is starting: said to be in front while the taskbar
        // still is, and nothing more is said when it takes its place.
        let told = known.told(game, taskbar);
        assert_eq!(told.window(taskbar, |_| true), (game, told));
        let took = Front {
            last: game,
            coming: 0,
        };
        assert_eq!(told.window(game, |_| true), (game, took));
        // It went before it got there, or another came.
        assert_eq!(told.window(taskbar, |_| false), (taskbar, known));
        assert_eq!(told.window(other, |_| true).0, other);
        // As most do: named at once.
        assert_eq!(known.told(game, game), took);
        // Said late, of a change that is over: what is named is in front.
        assert_eq!(known.told(game, other).window(other, |_| true).0, other);
        // Nothing known before the first.
        let first = Front { last: 0, coming: 0 }.told(game, taskbar);
        assert_eq!(first.window(taskbar, |_| true).0, game);
    }

    #[test]
    fn windows_overlay_hosts_never_count_as_full_screen_apps() {
        for host in [
            r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\TextInputHost.exe",
            r"c:\windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe",
            r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe",
            r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe",
        ] {
            assert!(is_shell_overlay_host(host), "{host}");
        }
        // The lock screen does cover the desktop; and a game or player named
        // like a host, outside Windows, stays a full-screen app.
        assert!(!is_shell_overlay_host(
            r"C:\Windows\SystemApps\Microsoft.LockApp_cw5n1h2txyewy\LockApp.exe"
        ));
        assert!(!is_shell_overlay_host(r"D:\Games\SearchHost.exe"));
        assert!(!is_shell_overlay_host(
            r"C:\Program Files\Player\player.exe"
        ));
        assert!(!is_shell_overlay_host("€"));
    }

    #[test]
    fn normalize_id_should_keep_packaged_app_ids_untouched() {
        let id = "shell:AppsFolder\\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App";
        assert_eq!(normalize_id(id), id);
    }
}
