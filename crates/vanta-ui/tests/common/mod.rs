//! Shared by the native tests and the examples: a card painter, a place
//! off every screen, reading a window's pixels, a device that can be
//! removed on purpose, and the guard that keeps a test from holding the
//! user's screen ([`desktop_guard`]), which runs in every program that has
//! this module.
#![allow(unsafe_code, dead_code)]

#[macro_use]
pub mod desktop_guard;
pub mod server;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::clip;
use vanta_ui::device::MakeD3d;
use vanta_ui::surface::{d2d, Paint};
use vanta_ui::tokens::{radius, Theme, BG_RAISED, LINE_SUBTLE};
use vanta_ui::ui::Ui;
use vanta_ui::widgets::scroll::ScrollView;
use windows::core::{Interface, Result, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT};
use windows::Win32::Graphics::Direct3D11on12::D3D11On12CreateDevice;
use windows::Win32::Graphics::Direct3D12::{
    D3D12CreateDevice, ID3D12CommandQueue, ID3D12Device, ID3D12Device5,
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HMONITOR,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS, PW_CLIENTONLY};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetSystemMetrics, GetWindowRect, PW_RENDERFULLCONTENT, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

/// A card: `bg.raised`, radius `r.lg`, a one-pixel `line.subtle` edge.
pub fn card(theme: Theme) -> Paint {
    Box::new(move |dc, size| {
        // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
        unsafe {
            let fill = dc.CreateSolidColorBrush(&d2d(BG_RAISED.get(theme)), None)?;
            let line = dc.CreateSolidColorBrush(&d2d(LINE_SUBTLE.get(theme)), None)?;
            let (mut dpi, mut _y) = (96.0, 96.0);
            dc.GetDpi(&mut dpi, &mut _y);
            let px = 96.0 / dpi;
            let r = radius::LG;
            dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: size.Width,
                        bottom: size.Height,
                    },
                    radiusX: r,
                    radiusY: r,
                },
                &fill,
            );
            let i = px / 2.0;
            dc.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: i,
                        top: i,
                        right: size.Width - i,
                        bottom: size.Height - i,
                    },
                    radiusX: r - i,
                    radiusY: r - i,
                },
                &line,
                px,
                None,
            );
        }
        Ok(())
    })
}

/// Every screen's rectangle, pixels.
pub fn screens() -> Vec<RECT> {
    unsafe extern "system" fn each(_: HMONITOR, _: HDC, at: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the vector below, alive through the walk; Windows
        // gives the screen's rectangle.
        unsafe { (*(data.0 as *mut Vec<RECT>)).push(*at) };
        true.into()
    }
    let mut found: Vec<RECT> = Vec::new();
    // SAFETY: `found` outlives the walk.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize));
    }
    assert!(!found.is_empty(), "no screen");
    found
}

/// A top-left corner left of every monitor, for windows nobody should see.
pub fn offscreen() -> (i32, i32) {
    // SAFETY: plain metric queries.
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN) - 4000,
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        )
    }
}

/// A pretended screen's work area there, and its scale: for what puts its
/// window on the screen itself.
pub fn offscreen_work() -> (RECT, f32) {
    let (left, top) = offscreen();
    let work = RECT {
        left,
        top,
        right: left + 1920,
        bottom: top + 1032,
    };
    (work, 1.25)
}

/// A window's pixels, BGRA, top row first.
pub struct Image {
    pub width: i32,
    pub height: i32,
    pub bgra: Vec<u8>,
}

impl Image {
    pub fn at(&self, x: i32, y: i32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.bgra[i],
            self.bgra[i + 1],
            self.bgra[i + 2],
            self.bgra[i + 3],
        ]
    }

    /// As RGB bytes, for a colour token's 0–255 values.
    pub fn rgb(&self, x: i32, y: i32) -> [u8; 3] {
        let [b, g, r, _] = self.at(x, y);
        [r, g, b]
    }

    /// A 32-bit BMP file.
    pub fn bmp(&self) -> Vec<u8> {
        let size = self.bgra.len() as u32;
        let mut out = Vec::with_capacity(54 + self.bgra.len());
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(54 + size).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&(-self.height).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(&self.bgra);
        out
    }
}

/// What the window shows, composition content included; the client area
/// only, or the whole window with its frame.
pub fn capture(hwnd: HWND, client_only: bool) -> Result<Image> {
    // SAFETY: GDI objects are made, used and released here; the bits are
    // read while the section is alive.
    unsafe {
        let mut r = RECT::default();
        if client_only {
            GetClientRect(hwnd, &mut r)?;
        } else {
            GetWindowRect(hwnd, &mut r)?;
        }
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let section = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let old = SelectObject(dc, section.into());
        let mut flags = PW_RENDERFULLCONTENT;
        if client_only {
            flags |= PW_CLIENTONLY.0;
        }
        let printed = PrintWindow(hwnd, dc, PRINT_WINDOW_FLAGS(flags)).as_bool();
        let bgra =
            std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(section.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        if !printed {
            return Err(windows::core::Error::from_thread());
        }
        Ok(Image {
            width,
            height,
            bgra,
        })
    }
}

/// Held by a test for as long as it uses [`removable`]: Direct3D 12 keeps
/// one device per adapter in a process, so tests running at the same time
/// would share it, and one test's removal would hit another test's drawing
/// (that crashed inside Direct3D 11On12 about one run in five).
pub fn exclusive() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The texts cut (an ellipsis, or lines left out) anywhere on a page that
/// `scroll` shows, from its top to its end. Asked for it at each step: a page
/// made again meanwhile has another.
pub fn cut_texts(ui: &Rc<Ui>, scroll: impl Fn() -> ScrollView) -> Vec<String> {
    let mut cut = std::collections::BTreeSet::new();
    let mut y = 0.0;
    for _ in 0..200 {
        scroll().scroll_to((0.0, y), false);
        ui.run_until(|| false, Duration::from_millis(150)).unwrap();
        clip::watch(true);
        ui.surfaces().redraw_all().unwrap();
        cut.extend(clip::take().into_iter().filter(|d| d.cut).map(|d| d.text));
        clip::watch(false);
        let state = scroll().state();
        if state.offset.1 + 1.0 >= state.extent.h - state.viewport.h {
            return cut.into_iter().collect();
        }
        y += state.viewport.h * 0.8;
    }
    panic!("the page has no end: {:?}", scroll().state());
}

/// A first Direct3D 11 device that the test can remove ([`remove`]): on
/// Direct3D 12 over WARP, so the loss is the one a driver reset or update
/// causes, in this process only and without touching the GPU. Its
/// replacements are plain WARP devices: Direct3D 12 keeps one device per
/// adapter, and would hand back the removed one while anything still holds
/// it.
pub fn removable() -> (MakeD3d, Rc<RefCell<Option<ID3D12Device>>>) {
    let slot = Rc::new(RefCell::new(None));
    let latest = Rc::clone(&slot);
    let make: MakeD3d = Box::new(move || {
        if latest.borrow().is_some() {
            return vanta_ui::device::warp_d3d();
        }
        // SAFETY: creation calls writing only their output slots.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
            let adapter: IDXGIAdapter = factory.EnumWarpAdapter()?;
            let mut d12: Option<ID3D12Device> = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut d12)?;
            let d12 = d12.ok_or_else(windows::core::Error::empty)?;
            let queue: ID3D12CommandQueue = d12.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })?;
            let mut d11: Option<ID3D11Device> = None;
            D3D11On12CreateDevice(
                &d12,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT.0,
                None,
                Some(&[Some(queue.cast()?)]),
                0,
                Some(&mut d11),
                None,
                None,
            )?;
            *latest.borrow_mut() = Some(d12);
            d11.ok_or_else(windows::core::Error::empty)
        }
    });
    (make, slot)
}

/// Removes the device [`removable`] made first.
pub fn remove(slot: &Rc<RefCell<Option<ID3D12Device>>>) {
    let d12 = slot.borrow().clone().expect("a device was made");
    let d5: ID3D12Device5 = d12.cast().expect("Direct3D 12 can remove devices");
    // SAFETY: removes this process's own test device.
    unsafe { d5.RemoveDevice() };
}

guard_from_the_start!(desktop_guard::start);

/// The process ids of every running dwm.exe.
pub fn compositors() -> Vec<u32> {
    desktop_guard::compositors()
}

/// The processor time [`desktop_guard`] has used so far: the tests'
/// machinery, not the code they measure.
pub fn guard_time() -> std::time::Duration {
    desktop_guard::time()
}

/// The threads of [`desktop_guard`].
pub fn guard_threads() -> Vec<u32> {
    desktop_guard::threads()
}

/// The laptop's pointer, moved to the middle of the screen while a test
/// opens popups, and put back where it was when dropped. A popup of a
/// window off every screen shows in the nearest work area, at a screen's
/// edge: a pointer resting there would hover its items.
pub struct Pointer(windows::Win32::Foundation::POINT);

impl Pointer {
    pub fn away() -> Self {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetCursorPos, GetSystemMetrics, SetCursorPos, SM_CXSCREEN, SM_CYSCREEN,
        };
        let mut was = windows::Win32::Foundation::POINT::default();
        // SAFETY: plain calls.
        unsafe {
            GetCursorPos(&mut was).unwrap();
            SetCursorPos(
                GetSystemMetrics(SM_CXSCREEN) / 2,
                GetSystemMetrics(SM_CYSCREEN) / 2,
            )
            .unwrap();
        }
        Self(was)
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        // SAFETY: a plain call.
        let _ =
            unsafe { windows::Win32::UI::WindowsAndMessaging::SetCursorPos(self.0.x, self.0.y) };
    }
}

/// The shown windows `owner` owns.
pub fn owned(owner: windows::Win32::Foundation::HWND) -> Vec<windows::Win32::Foundation::HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetTopWindow, GetWindow, IsWindowVisible, GW_HWNDNEXT, GW_OWNER,
    };
    let mut out = Vec::new();
    // SAFETY: plain queries; a window that goes while it is walked ends
    // the walk.
    unsafe {
        let mut h = GetTopWindow(None).ok();
        while let Some(w) = h {
            if GetWindow(w, GW_OWNER).ok() == Some(owner) && IsWindowVisible(w).as_bool() {
                out.push(w);
            }
            h = GetWindow(w, GW_HWNDNEXT).ok();
        }
    }
    out
}
