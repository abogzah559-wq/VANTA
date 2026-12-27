//! A window of exact pixels over one screen (`07` P4): the calibration's
//! test pattern, drawn one to one with GDI, so that its single-pixel lines
//! stay single pixels (a composition surface is scaled and filtered). It
//! never takes the focus or the pointer's clicks from the window above it.

#![allow(unsafe_code)] // Win32 below.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, SetDIBitsToDevice, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowLongPtrW, ShowWindow,
    GWLP_HWNDPARENT, MA_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_MOUSEACTIVATE,
    WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::calibration_patterns::Canvas;

thread_local! {
    /// What each window of this thread shows, by its handle.
    static SHOWN: RefCell<HashMap<isize, Canvas>> = RefCell::default();
}

/// The window; closed when dropped.
pub struct PatternWindow {
    hwnd: HWND,
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: a paint of this thread's window, ended below; the
            // bits are the canvas's, alive while it is borrowed.
            unsafe {
                let dc = BeginPaint(hwnd, &mut ps);
                SHOWN.with(|s| {
                    if let Some(c) = s.borrow().get(&(hwnd.0 as isize)) {
                        let info = BITMAPINFO {
                            bmiHeader: BITMAPINFOHEADER {
                                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                                biWidth: c.width as i32,
                                biHeight: -(c.height as i32),
                                biPlanes: 1,
                                biBitCount: 32,
                                biCompression: BI_RGB.0,
                                ..Default::default()
                            },
                            ..Default::default()
                        };
                        SetDIBitsToDevice(
                            dc,
                            0,
                            0,
                            c.width,
                            c.height,
                            0,
                            0,
                            0,
                            c.height,
                            c.bgra.as_ptr().cast(),
                            &info,
                            DIB_RGB_COLORS,
                        );
                    }
                });
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // SAFETY: the window's own message, passed on.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

impl PatternWindow {
    /// A hidden window over `rect` (left, top, right, bottom, desktop
    /// pixels), above every window that is not topmost.
    pub fn new(rect: [i32; 4]) -> Result<Self> {
        // SAFETY: the class is registered once per process (a second
        // registration fails harmlessly); the window is this thread's.
        unsafe {
            let inst = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: inst.into(),
                lpszClassName: w!("VantaCalibrationPattern"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("VantaCalibrationPattern"),
                w!("VANTA calibration"),
                WS_POPUP,
                rect[0],
                rect[1],
                (rect[2] - rect[0]).max(1),
                (rect[3] - rect[1]).max(1),
                None,
                None,
                Some(inst.into()),
                None,
            )?;
            Ok(Self { hwnd })
        }
    }

    /// Shows `canvas` (the window's size) at once, without taking the
    /// focus.
    pub fn show(&self, canvas: Canvas) {
        SHOWN.with(|s| s.borrow_mut().insert(self.hwnd.0 as isize, canvas));
        // SAFETY: this thread's window.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    pub fn hide(&self) {
        // SAFETY: this thread's window.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// What it shows.
    pub fn picture(&self) -> Option<Canvas> {
        SHOWN.with(|s| s.borrow().get(&(self.hwnd.0 as isize)).cloned())
    }

    /// Makes `above` its owned window, so that it stays above it.
    pub fn own(&self, above: HWND) {
        // SAFETY: both windows are this thread's.
        unsafe {
            SetWindowLongPtrW(above, GWLP_HWNDPARENT, self.hwnd.0 as isize);
        }
    }
}

impl Drop for PatternWindow {
    fn drop(&mut self) {
        SHOWN.with(|s| s.borrow_mut().remove(&(self.hwnd.0 as isize)));
        // SAFETY: this thread's window, made in `new`.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
