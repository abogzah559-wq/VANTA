//! Peek: a window's picture shown full size where the window is, while the
//! pointer rests on its preview. A stand-in of VANTA's own: only its HWND
//! changes; the window is never restored, activated, moved or messaged, and
//! DWM keeps its pixels up to date without a capture loop. Ported from
//! Muelle 0.1.34 (`apps/dock/src/multi_window_view/peek.rs`, MIT), with its
//! tests; errors are `windows::core` ones here.
//!
//! `#![allow(unsafe_code)]`: the stand-in is a Win32 window with no safe
//! wrapper.
#![allow(unsafe_code)]

use std::time::{Duration, Instant};

use windows::core::{w, Error, Result};
use windows::Win32::{
    Foundation::{E_FAIL, HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongW, GetWindowPlacement,
        IsIconic, IsWindow, IsWindowVisible, RegisterClassW, SetLayeredWindowAttributes,
        SetWindowPos, GWL_EXSTYLE, HTTRANSPARENT, LWA_ALPHA, MA_NOACTIVATE, SWP_NOACTIVATE,
        SWP_SHOWWINDOW, WINDOWPLACEMENT, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSW,
        WPF_RESTORETOMAXIMIZED, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    },
};

use crate::thumbnails::Thumbnails;
use crate::tracker;

/// How long the pointer rests on a preview before its window is peeked.
pub const DWELL: Duration = Duration::from_millis(250);

/// The wait before a peek: one attempt per uninterrupted rest.
#[derive(Default)]
pub struct Dwell {
    target: Option<isize>,
    entered: Option<Instant>,
    attempted: bool,
}

impl Dwell {
    /// The pointer is now on `target`'s preview (none: on no preview);
    /// whether that changed.
    pub fn target(&mut self, target: Option<isize>, now: Instant) -> bool {
        if self.target == target {
            return false;
        }
        self.target = target;
        self.entered = target.map(|_| now);
        self.attempted = false;
        true
    }

    /// One attempt per uninterrupted hover, including failures. No retry loop.
    pub fn due(&mut self, now: Instant) -> Option<isize> {
        if self.attempted || now.saturating_duration_since(self.entered?) < DWELL {
            return None;
        }
        self.attempted = true;
        self.target
    }

    /// When the attempt is due, if it is still to come.
    pub fn due_at(&self) -> Option<Instant> {
        if self.attempted {
            return None;
        }
        self.target?;
        self.entered.map(|at| at + DWELL)
    }
}

fn workspace_rect(rect: RECT, info: MONITORINFO, tool: bool) -> RECT {
    let (dx, dy) = if tool {
        (0, 0)
    } else {
        (
            info.rcWork.left - info.rcMonitor.left,
            info.rcWork.top - info.rcMonitor.top,
        )
    };
    RECT {
        left: rect.left + dx,
        top: rect.top + dy,
        right: rect.right + dx,
        bottom: rect.bottom + dy,
    }
}

fn fail(what: &str) -> Error {
    Error::new(E_FAIL, what)
}

/// Where `source` is shown, or would be restored to (a minimised one; a
/// snapped one at `remembered`, its rectangle before it was minimised).
fn bounds(source: HWND, remembered: Option<RECT>) -> Result<RECT> {
    // These queries do not send synchronous messages to the source's UI thread.
    // SAFETY: plain queries.
    let (exists, visible) = unsafe { (IsWindow(Some(source)), IsWindowVisible(source)) };
    if !exists.as_bool() || !visible.as_bool() {
        return Err(fail("preview source disappeared"));
    }
    let mut cloak = 0u32;
    // SAFETY: the value lives through the call.
    let cloaked = unsafe {
        DwmGetWindowAttribute(
            source,
            DWMWA_CLOAKED,
            (&raw mut cloak).cast(),
            size_of::<u32>() as u32,
        )
    };
    if cloaked.is_ok() && cloak != 0 {
        return Err(fail("preview source is on another desktop"));
    }
    // SAFETY: a plain query.
    let rect = if unsafe { IsIconic(source) }.as_bool() {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure lives through the call.
        unsafe { GetWindowPlacement(source, &mut placement) }?;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure lives through the call.
        let known = unsafe {
            GetMonitorInfoW(
                MonitorFromWindow(source, MONITOR_DEFAULTTONEAREST),
                &mut info,
            )
        };
        if !known.as_bool() {
            return Err(fail("preview monitor disappeared"));
        }
        if placement.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0 {
            info.rcWork
        } else if let Some(rect) = remembered {
            // A snapped window's normal placement can still be its pre-snap rect.
            rect
        } else {
            // SAFETY: a plain query.
            let tool =
                unsafe { GetWindowLongW(source, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW.0 != 0;
            workspace_rect(placement.rcNormalPosition, info, tool)
        }
    } else {
        tracker::screen_rect(source.0 as isize)
            .ok_or_else(|| fail("preview geometry unavailable"))?
            .0
    };
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return Err(fail("empty preview geometry"));
    }
    Ok(rect)
}

/// A window peeked (see the module): it goes when dropped.
pub struct Preview {
    hwnd: HWND,
    thumbnails: Thumbnails,
}

impl Preview {
    /// Peeks `source` under `picker` (the previews' window), where it is
    /// or would be restored to (see [`bounds`]).
    pub fn show(source: isize, picker: HWND, remembered: Option<RECT>) -> Result<Self> {
        let rect = bounds(HWND(source as *mut _), remembered)?;
        Self::at(source, picker, rect)
    }

    /// The stand-in's window.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    fn at(source: isize, picker: HWND, rect: RECT) -> Result<Self> {
        // SAFETY: a plain query.
        let instance = unsafe { GetModuleHandleW(None) }?;
        let class = w!("VantaWindowPeek");
        // SAFETY: the class lives for the process; its procedure is a plain
        // function. Registering it again fails harmlessly.
        unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            });
        }
        // SAFETY: the class is registered above.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT,
                class,
                w!(""),
                WS_POPUP,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }?;
        // From here, failures release both the DWM relationship and our window.
        let mut preview = Self {
            hwnd,
            thumbnails: Thumbnails::new(hwnd),
        };
        // SAFETY: our own live window.
        unsafe {
            SetLayeredWindowAttributes(
                hwnd,
                windows::Win32::Foundation::COLORREF(0),
                255,
                LWA_ALPHA,
            )?;
        }
        preview.thumbnails.sync(&[source]);
        let placed = preview.thumbnails.place_preview(
            source,
            RECT {
                left: 0,
                top: 0,
                right: rect.right - rect.left,
                bottom: rect.bottom - rect.top,
            },
            255,
        );
        if placed.is_none() {
            return Err(fail("DWM preview unavailable"));
        }
        // Insert below the picker so neither its controls nor its mouse target
        // are obscured. No source HWND is ever passed to SetWindowPos.
        // SAFETY: our own live window.
        unsafe {
            SetWindowPos(
                hwnd,
                Some(picker),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        Ok(preview)
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.thumbnails.sync(&[]);
        // SAFETY: our own window, destroyed once.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // SAFETY: the window's own message, passed on.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

#[cfg(test)]
mod tests;
