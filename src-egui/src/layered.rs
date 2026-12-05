//! A see-through window's picture: what the taskbar clock and VANTA's
//! notification card are both drawn with.

#![allow(unsafe_code)]

use std::time::Duration;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage,
    UpdateLayeredWindow, MSG, PM_REMOVE, QS_ALLINPUT, ULW_ALPHA,
};

/// Puts premultiplied BGRA pixels on a see-through window at a place, the
/// whole of it `alpha` (0 to 255) strong.
pub fn paint(window: HWND, x: i32, y: i32, w: u32, h: u32, pixels: &[u8], alpha: u8) {
    // SAFETY: GDI objects made, used and freed here; `bits` points at
    // `w * h * 4` bytes owned by the bitmap until it is deleted.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        if let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() && pixels.len() == (w * h * 4) as usize {
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len());
                let old = SelectObject(dc, bitmap.into());
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: alpha,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    window,
                    None,
                    Some(&POINT { x, y }),
                    Some(&SIZE {
                        cx: w as i32,
                        cy: h as i32,
                    }),
                    Some(dc),
                    Some(&POINT { x: 0, y: 0 }),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                SelectObject(dc, old);
            }
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(dc);
    }
}

/// Handles what Windows sent this thread's windows, then sleeps until
/// `wait` has passed or something arrives.
pub fn rest(wait: Duration) {
    // SAFETY: this thread's own message queue.
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        MsgWaitForMultipleObjects(None, false, wait.as_millis() as u32, QS_ALLINPUT);
    }
}
