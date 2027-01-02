//! Copying what the screen shows: a rectangle of it, or one of this
//! program's windows as DWM draws it (the bar's minimise effect, `04`
//! S1.9).
//!
//! A port of Muelle 0.1.34's `crates/muelle-shell/src/screen.rs` (MIT).

// `allow(unsafe_code)`: GDI copies the screen; it has no safe wrapper.
#![allow(unsafe_code)]

use std::{ffi::c_void, mem::size_of};

use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HDC,
        SRCCOPY,
    },
    Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS},
};

use crate::icons::IconImage;

/// `PW_RENDERFULLCONTENT`: what DWM shows in the window, and not only what
/// it draws itself.
const AS_SHOWN: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);

/// Captures `rect` (screen coordinates) as opaque BGRA pixels, top row first.
#[must_use]
pub fn capture(rect: RECT) -> Option<IconImage> {
    let size = (rect.right - rect.left, rect.bottom - rect.top);
    drawn(size, |screen, memory| {
        // SAFETY: both contexts live through the call.
        unsafe {
            BitBlt(
                memory,
                0,
                0,
                size.0,
                size.1,
                Some(screen),
                rect.left,
                rect.top,
                SRCCOPY | CAPTUREBLT,
            )
        }
        .is_ok()
    })
}

/// What a window of this program shows, `size` pixels of it from its top
/// left corner, over black, whatever covers it on the screen: DWM draws it,
/// other programs' live pictures in it too.
#[must_use]
pub fn print(window: isize, size: (i32, i32)) -> Option<IconImage> {
    drawn(size, |_, memory| {
        // SAFETY: a window that has gone makes it fail.
        unsafe { PrintWindow(HWND(window as *mut _), memory, AS_SHOWN) }.as_bool()
    })
}

/// `size` pixels that `draw` puts in the second context (the first is the
/// screen's), made opaque.
fn drawn((width, height): (i32, i32), draw: impl FnOnce(HDC, HDC) -> bool) -> Option<IconImage> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative height: top-down rows.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: Every GDI object created here is released before returning, and
    // `bits` points to `width * height * 4` bytes owned by the DIB section
    // while it is alive.
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let image = match bitmap {
            Ok(bitmap) if !bits.is_null() => {
                let previous = SelectObject(memory, bitmap.into());
                let image = draw(screen, memory).then(|| {
                    let len = (width * height * 4) as usize;
                    let mut bgra = std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec();
                    // GDI leaves the alpha byte undefined.
                    bgra.as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .for_each(|pixel| pixel[3] = 255);
                    IconImage {
                        width: width as u32,
                        height: height as u32,
                        bgra,
                    }
                });
                SelectObject(memory, previous);
                let _ = DeleteObject(bitmap.into());
                image
            }
            _ => None,
        };
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        image
    }
}
