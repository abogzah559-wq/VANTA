//! The graphics device: Direct3D 11, Direct2D on it, and the composition
//! graphics device that makes drawing surfaces from them.
//!
//! When the GPU is lost (driver update or reset, an external GPU unplugged,
//! some sleep/resume cycles) the Direct3D device is "removed". Windows
//! signals an event for it ([`Device::removed_event`]); the UI thread waits
//! on that event next to its messages, so nothing polls. Recovery makes a
//! new device, hands it to the same composition graphics device, and
//! redraws every surface: their content was lost with the old device.
//!
//! `#![allow(unsafe_code)]`: Direct3D, Direct2D and the composition interop
//! interfaces are COM calls with no safe wrapper.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};

use windows::core::{Interface, Result};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, ID2D1Device, ID2D1Factory1, D2D1_CREATION_PROPERTIES, D2D1_DEBUG_LEVEL_NONE,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_THREADING_MODE_MULTI_THREADED,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Device4, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_FLAG, D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIDevice3};
use windows::Win32::System::Threading::CreateEventW;
use windows::Win32::System::WinRT::Composition::{
    ICompositionGraphicsDeviceInterop, ICompositorInterop,
};
use windows::UI::Composition::{CompositionGraphicsDevice, Compositor};

/// Makes a Direct3D 11 device. A test can replace this to use a device it
/// can remove on purpose.
pub type MakeD3d = Box<dyn Fn() -> Result<ID3D11Device>>;

/// Direct3D, Direct2D and composition, on the UI thread.
pub struct Device {
    compositor: Compositor,
    graphics: RefCell<CompositionGraphicsDevice>,
    make: MakeD3d,
    current: RefCell<Current>,
    small: Option<Small>,
    trims: Cell<u32>,
}

/// What draws small surfaces: WARP on the UI's thread alone.
///
/// WARP spreads a drawing, however small, over every processor: each of a
/// clock's or an overlay's second woke its threads eight times, more on a PC
/// with more processors, for a tenth of a millisecond's work. On one thread a
/// large picture would take 3.5 times as long: those stay with the other.
struct Small {
    graphics: RefCell<CompositionGraphicsDevice>,
    current: RefCell<(ID3D11Device, ID2D1Device)>,
}

/// The most pixels a small surface has: an overlay's plate, a bar's part, a
/// row's text.
const SMALL: i64 = 200_000;

struct Current {
    d3d: ID3D11Device,
    d2d: ID2D1Device,
    /// Signalled by Windows when `d3d` is removed.
    removed: HANDLE,
    /// The registration of `removed`; none where the device has no event
    /// (then a failed paint or a resume finds the loss).
    cookie: Option<u32>,
    /// How many times a lost device was replaced.
    recoveries: u32,
}

impl Drop for Current {
    fn drop(&mut self) {
        // SAFETY: the cookie and the event belong to this device; the event is
        // closed once, after Windows stops using it.
        unsafe {
            if let (Some(cookie), Ok(d4)) = (self.cookie, self.d3d.cast::<ID3D11Device4>()) {
                d4.UnregisterDeviceRemoved(cookie);
            }
            let _ = CloseHandle(self.removed);
        }
    }
}

/// The device VANTA draws with: WARP (software), the GPU only when WARP is
/// unavailable. Surfaces are drawn once per change and the compositor does
/// the per-frame work, so drawing on the CPU costs nothing at rest, and the
/// process stays small: measured with `examples/device-cost.rs`, 3 MB of
/// private bytes for the device against 52 MB once the GPU driver is
/// loaded. It also leaves the GPU to the game. `refs/Muelle` draws its
/// dock on WARP too.
pub fn default_d3d() -> Result<ID3D11Device> {
    warp_d3d().or_else(|_| hardware_d3d())
}

/// A device on the default GPU.
pub fn hardware_d3d() -> Result<ID3D11Device> {
    d3d(D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_FLAG(0))
}

/// A software device (WARP).
pub fn warp_d3d() -> Result<ID3D11Device> {
    d3d(D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_FLAG(0))
}

fn d3d(kind: D3D_DRIVER_TYPE, more: D3D11_CREATE_DEVICE_FLAG) -> Result<ID3D11Device> {
    let mut device = None;
    // SAFETY: Direct3D writes only the output slot it is given.
    unsafe {
        D3D11CreateDevice(
            None,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | more,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    device.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
}

impl Current {
    fn new(make: &MakeD3d, recoveries: u32) -> Result<Self> {
        let d3d = make()?;
        let dxgi: IDXGIDevice = d3d.cast()?;
        let props = D2D1_CREATION_PROPERTIES {
            threadingMode: D2D1_THREADING_MODE_MULTI_THREADED,
            debugLevel: D2D1_DEBUG_LEVEL_NONE,
            options: D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
        };
        // SAFETY: plain object creation; the event is closed in `Drop`.
        unsafe {
            let d2d = D2D1CreateDevice(&dxgi, Some(&props))?;
            let removed = CreateEventW(None, false, false, None)?;
            let cookie = d3d
                .cast::<ID3D11Device4>()
                .and_then(|d4| d4.RegisterDeviceRemovedEvent(removed))
                .ok();
            Ok(Self {
                d3d,
                d2d,
                removed,
                cookie,
                recoveries,
            })
        }
    }
}

/// What makes surfaces drawn with `d2d`.
fn graphics_on(compositor: &Compositor, d2d: &ID2D1Device) -> Result<CompositionGraphicsDevice> {
    let interop: ICompositorInterop = compositor.cast()?;
    // SAFETY: the Direct2D device outlives the call; composition keeps its
    // own reference.
    unsafe { interop.CreateGraphicsDevice(d2d) }
}

impl Small {
    /// Its shapes are of `like`'s factory: one kept from a drawing on the
    /// one is good on the other.
    fn device(like: &ID2D1Device) -> Result<(ID3D11Device, ID2D1Device)> {
        let d3d = d3d(
            D3D_DRIVER_TYPE_WARP,
            D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
        )?;
        let dxgi: IDXGIDevice = d3d.cast()?;
        // SAFETY: plain object creation.
        let d2d = unsafe {
            let factory: ID2D1Factory1 = like.GetFactory()?.cast()?;
            factory.CreateDevice(&dxgi)?
        };
        Ok((d3d, d2d))
    }

    fn new(compositor: &Compositor, like: &ID2D1Device) -> Result<Self> {
        let current = Self::device(like)?;
        Ok(Self {
            graphics: RefCell::new(graphics_on(compositor, &current.1)?),
            current: RefCell::new(current),
        })
    }
}

impl Device {
    /// The default device ([`default_d3d`]) for `compositor`, and one of
    /// its own for what is small.
    pub fn new(compositor: &Compositor) -> Result<Self> {
        let mut device = Self::with(compositor, Box::new(default_d3d))?;
        let small = Small::new(compositor, &device.current.borrow().d2d);
        // Without it the one draws it all.
        device.small = small.ok();
        Ok(device)
    }

    /// A device whose Direct3D devices come from `make`.
    pub fn with(compositor: &Compositor, make: MakeD3d) -> Result<Self> {
        let current = Current::new(&make, 0)?;
        Ok(Self {
            compositor: compositor.clone(),
            graphics: RefCell::new(graphics_on(compositor, &current.d2d)?),
            make,
            current: RefCell::new(current),
            small: None,
            trims: Cell::new(0),
        })
    }

    pub fn compositor(&self) -> &Compositor {
        &self.compositor
    }

    /// Whether a surface of `width` by `height` pixels is drawn by the
    /// device for small ones.
    pub(crate) fn is_small(&self, width: i32, height: i32) -> bool {
        self.small.is_some() && i64::from(width) * i64::from(height) <= SMALL
    }

    /// The device that draws surfaces, small ones or the others.
    pub(crate) fn graphics(&self, small: bool) -> CompositionGraphicsDevice {
        match &self.small {
            Some(s) if small => s.graphics.borrow().clone(),
            _ => self.graphics.borrow().clone(),
        }
    }

    /// Surfaces made from now on lie in textures of their own, apart from
    /// those before; the devices they are drawn with stay
    /// ([`crate::surface::Surfaces::gather`]).
    pub(crate) fn start_anew(&self) -> Result<()> {
        let graphics = graphics_on(&self.compositor, &self.current.borrow().d2d)?;
        if let Some(small) = &self.small {
            let its = graphics_on(&self.compositor, &small.current.borrow().1)?;
            small.graphics.replace(its);
        }
        self.graphics.replace(graphics);
        Ok(())
    }

    /// Gives Windows back the memory kept of what was drawn and is gone
    /// (12 MB after a walk through the settings window's pages).
    pub fn trim(&self) -> Result<()> {
        self.trims.set(self.trims.get() + 1);
        self.graphics.borrow().Trim()?;
        let current = self.current.borrow();
        // SAFETY: nothing is drawing: between two paints on the device's own
        // thread.
        unsafe {
            current.d2d.ClearResources(0);
            current.d3d.cast::<IDXGIDevice3>()?.Trim();
        }
        if let Some(small) = &self.small {
            small.graphics.borrow().Trim()?;
            let (d3d, d2d) = &*small.current.borrow();
            // SAFETY: as above.
            unsafe {
                d2d.ClearResources(0);
                d3d.cast::<IDXGIDevice3>()?.Trim();
            }
        }
        Ok(())
    }

    pub fn d3d(&self) -> ID3D11Device {
        self.current.borrow().d3d.clone()
    }

    /// Signalled when the current Direct3D device is removed.
    pub fn removed_event(&self) -> HANDLE {
        self.current.borrow().removed
    }

    /// True when the current Direct3D device was removed.
    pub fn is_lost(&self) -> bool {
        // SAFETY: a read-only query on the device's own thread.
        let gone = |d: &ID3D11Device| unsafe { d.GetDeviceRemovedReason().is_err() };
        let small = self.small.as_ref();
        gone(&self.current.borrow().d3d) || small.is_some_and(|s| gone(&s.current.borrow().0))
    }

    /// How many times it gave memory back ([`Device::trim`]).
    pub fn trims(&self) -> u32 {
        self.trims.get()
    }

    /// How many times a lost device was replaced.
    pub fn recoveries(&self) -> u32 {
        self.current.borrow().recoveries
    }

    /// Replaces a lost device: a new Direct3D and Direct2D device for the
    /// same composition graphics device. The caller redraws every surface.
    /// Returns false when the device was not lost.
    pub fn recover_if_lost(&self) -> Result<bool> {
        if !self.is_lost() {
            return Ok(false);
        }
        self.replace()?;
        Ok(true)
    }

    /// Replaces the device whether or not it was lost.
    pub fn replace(&self) -> Result<()> {
        let recoveries = self.current.borrow().recoveries + 1;
        let next = Current::new(&self.make, recoveries)?;
        let interop: ICompositionGraphicsDeviceInterop = self.graphics.borrow().cast()?;
        // SAFETY: composition takes its own reference to the new device.
        unsafe { interop.SetRenderingDevice(&next.d2d)? };
        if let Some(small) = &self.small {
            let its = Small::device(&next.d2d)?;
            let interop: ICompositionGraphicsDeviceInterop = small.graphics.borrow().cast()?;
            // SAFETY: as above.
            unsafe { interop.SetRenderingDevice(&its.1)? };
            *small.current.borrow_mut() = its;
        }
        *self.current.borrow_mut() = next;
        Ok(())
    }
}
