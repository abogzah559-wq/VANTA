//! The cross-fade of the desktop's surfaces when a kit goes on or comes
//! off (`04` S7): each VANTA surface that shows (every bar, the clock over
//! Windows' taskbar, the overlay's plate, the open island) is taken as the
//! screen shows it, laid over itself in a window of its own that the
//! pointer passes through ([`vanta_ui::Window::overlay`]), and faded out
//! over [`FADE`] while the new look goes on underneath: the old look
//! fades into the new wherever a surface is drawn again or made again.
//! With reduced motion the fade is `02` §5's short one.
//!
//! The pictures are read from the screen with GDI, which gives what the
//! desktop compositor shows, so on Windows 10 and 11 alike; they stay in
//! memory and go with their windows.
//!
//! `#![allow(unsafe_code)]`: the screen is read with GDI calls.

#![allow(unsafe_code)]

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vanta_ui::surface::Surface;
use vanta_ui::tokens::motion::REDUCED_FADE;
use vanta_ui::tokens::Theme;
use vanta_ui::widgets::picture::{draw_pixels, Pixels};
use vanta_ui::{Ui, Window};
use windows::core::{Result, HSTRING};
use windows::Foundation::Size;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, MonitorFromRect,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
    MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindowVisible};
use windows_numerics::Vector2;

/// How long the old look takes to fade into the new, seconds (`04` S7).
pub const FADE: f32 = 0.4;

thread_local! {
    /// How long the last fade took, from its start to its windows' end,
    /// and how many surfaces it covered (tests).
    static LAST: Cell<Option<(Duration, usize)>> = const { Cell::new(None) };
}

/// How long the last fade took, and how many surfaces it covered (tests).
pub fn last() -> Option<(Duration, usize)> {
    LAST.with(Cell::get)
}

/// Where VANTA's surfaces show now, physical pixels.
pub fn surfaces() -> Vec<RECT> {
    let mut windows = super::bar::windows();
    windows.extend(super::overlay::window());
    let mut rects: Vec<RECT> = windows.iter().filter_map(shown_rect).collect();
    // Its window is as large as its largest panel.
    if super::island::shows() {
        rects.extend(super::island::place());
    }
    rects.extend(super::clock_free::standing());
    rects.retain(|r| r.right > r.left && r.bottom > r.top);
    rects
}

/// `window`'s rectangle while it shows.
fn shown_rect(window: &Window) -> Option<RECT> {
    let hwnd = window.hwnd()?;
    let mut r = RECT::default();
    // SAFETY: plain queries on a window of this thread.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return None;
        }
        GetWindowRect(hwnd, &mut r).ok()?;
    }
    Some(r)
}

/// `rect` of the screen as it shows now, opaque.
fn grab(rect: RECT) -> Option<Pixels> {
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // From the top down.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: GDI objects made, used and let go here; the bits are read
    // while the section lives, within its size.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let memory = CreateCompatibleDC(Some(screen));
        let mut bits = std::ptr::null_mut();
        let section = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let mut out = None;
        if let Ok(section) = section {
            let old = SelectObject(memory, section.into());
            let copied = BitBlt(
                memory,
                0,
                0,
                w,
                h,
                Some(screen),
                rect.left,
                rect.top,
                SRCCOPY | CAPTUREBLT,
            );
            if copied.is_ok() && !bits.is_null() {
                let len = (w as usize) * (h as usize) * 4;
                let mut bgra = std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec();
                // GDI leaves the alpha unset: the screen is opaque.
                for px in bgra.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
                out = Some(Pixels {
                    width: w as u32,
                    height: h as u32,
                    bgra,
                });
            }
            SelectObject(memory, old);
            let _ = DeleteObject(section.into());
        }
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        out
    }
}

/// The surfaces covered by what they showed, until they fade.
pub struct Covers {
    windows: Vec<(Window, Surface)>,
}

impl Covers {
    /// How many surfaces it covers.
    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    /// Fades them out over [`FADE`] (`02` §5's short fade with reduced
    /// motion), then closes their windows.
    pub fn fade(self, ui: &Rc<Ui>) {
        let started = Instant::now();
        let count = self.windows.len();
        if count == 0 {
            return;
        }
        let seconds = if ui.motion().reduced() {
            REDUCED_FADE
        } else {
            FADE
        };
        for (window, _) in &self.windows {
            let faded = ui
                .motion()
                .keyframes(seconds, &[(0.0, 1.0), (1.0, 0.0)])
                .and_then(|a| window.root().StartAnimation(&HSTRING::from("Opacity"), &a));
            if let Err(e) = faded {
                crate::log::error("kits", &e);
            }
        }
        let after = Duration::from_secs_f32(seconds);
        let done = ui.after(after, move || {
            for (window, _) in &self.windows {
                window.close();
            }
            LAST.with(|l| l.set(Some((started.elapsed(), count))));
        });
        if let Err(e) = done {
            crate::log::error("kits", &e);
        }
    }
}

/// Covers each of `rects` (physical pixels) with what it shows now, in a
/// window of its own over it.
pub fn cover(ui: &Rc<Ui>, rects: &[RECT]) -> Covers {
    let mut windows = Vec::new();
    for &rect in rects {
        let Some(pixels) = grab(rect) else {
            continue;
        };
        match lay_over(ui, rect, pixels) {
            Ok(w) => windows.push(w),
            Err(e) => crate::log::error("kits", &e),
        }
    }
    Covers { windows }
}

/// A window at `rect` showing `pixels`, on top, the pointer through it.
fn lay_over(ui: &Rc<Ui>, rect: RECT, pixels: Pixels) -> Result<(Window, Surface)> {
    // SAFETY: a plain query.
    let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) };
    let scale = super::bar::monitor_scale(monitor).max(0.1);
    let window = Window::overlay(ui, rect, Theme::Dark, scale)?;
    let size = Size {
        Width: pixels.width as f32 / scale,
        Height: pixels.height as f32 / scale,
    };
    let pixels = Rc::new(pixels);
    let surface = ui.surfaces().create(
        size,
        scale,
        Box::new(move |dc, s| draw_pixels(dc, &pixels, (0.0, 0.0, s.Width, s.Height))),
    )?;
    let sprite = ui.compositor().CreateSpriteVisual()?;
    sprite.SetBrush(surface.brush())?;
    sprite.SetSize(Vector2 {
        X: size.Width,
        Y: size.Height,
    })?;
    window.root().Children()?.InsertAtTop(&sprite)?;
    window.show(false);
    Ok((window, surface))
}
