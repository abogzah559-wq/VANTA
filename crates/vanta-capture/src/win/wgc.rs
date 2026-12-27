//! A window or a screen through `Windows.Graphics.Capture` (`05` C1): the
//! compositor hands over a texture on the graphics card each time what is
//! captured changed. The newest one is held and encoded from where it lies:
//! no copy of it is made.

use super::screens::is_there;
use super::{fail, qpc_100ns, Bell};
use crate::source::Area;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{h, Interface, Result, HSTRING};
use windows::Foundation::Metadata::ApiInformation;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{E_INVALIDARG, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D, D3D11_TEXTURE2D_DESC};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{ClientToScreen, HMONITOR};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

/// Pictures Windows keeps ready: one held here, one being drawn, and one
/// more so that a late look loses none.
const BUFFERS: i32 = 3;

/// How long a window may take to be one that can be captured: Windows
/// refuses one that isn't shown yet, as a game's is while it opens.
const OPENS: Duration = Duration::from_millis(500);

const SESSION: &HSTRING = h!("Windows.Graphics.Capture.GraphicsCaptureSession");

/// Whether this Windows' capture has the property.
fn has(property: &HSTRING) -> bool {
    ApiInformation::IsPropertyPresent(SESSION, property).unwrap_or(false)
}

/// The window as something to capture; one that is just opening is waited
/// for.
fn window_item(
    interop: &IGraphicsCaptureItemInterop,
    window: isize,
) -> Result<GraphicsCaptureItem> {
    let end = Instant::now() + OPENS;
    loop {
        // SAFETY: Windows checks the handle; a stale one is an error.
        match unsafe { interop.CreateForWindow(HWND(window as *mut _)) } {
            Err(e) if e.code() == E_INVALIDARG && is_there(window) && Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(20));
            }
            made => return made,
        }
    }
}

/// What this Windows can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Abilities {
    /// It can capture at all.
    pub works: bool,
    /// The pointer can be left out (10 2004).
    pub pointer: bool,
    /// The coloured border around what is captured can be left out (11).
    pub no_border: bool,
    /// It can be told how often a picture is wanted.
    pub rate: bool,
}

pub fn abilities() -> Abilities {
    Abilities {
        works: GraphicsCaptureSession::IsSupported().unwrap_or(false),
        pointer: has(h!("IsCursorCaptureEnabled")),
        no_border: has(h!("IsBorderRequired")),
        rate: has(h!("MinUpdateInterval")),
    }
}

/// What to hand over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Window { handle: isize, inside: bool },
    Screen(isize),
}

/// How to hand it over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wish {
    pub cursor: bool,
    /// The least time between two pictures, 100 ns.
    pub least: i64,
    /// The light itself (an HDR screen's), not an ordinary picture of it.
    pub light: bool,
}

impl Wish {
    fn format(&self) -> DirectXPixelFormat {
        if self.light {
            DirectXPixelFormat::R16G16B16A16Float
        } else {
            DirectXPixelFormat::B8G8R8A8UIntNormalized
        }
    }
}

struct Held {
    texture: ID3D11Texture2D,
    /// What of the texture is the picture.
    content: (u32, u32),
    // Closed when the next one takes its place: until then Windows does not
    // draw in the texture.
    frame: Direct3D11CaptureFrame,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.frame.Close();
    }
}

struct Running {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    arrived: i64,
    size: SizeInt32,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.arrived);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

pub struct Compositor {
    target: Target,
    wish: Wish,
    abilities: Abilities,
    device: IDirect3DDevice,
    item: GraphicsCaptureItem,
    closed: i64,
    gone: Arc<AtomicBool>,
    bell: Arc<Bell>,
    // Dropped in this order: the picture before the pool it is from.
    held: Option<Held>,
    running: Option<Running>,
}

impl Drop for Compositor {
    fn drop(&mut self) {
        self.stop();
        let _ = self.item.RemoveClosed(self.closed);
    }
}

impl Compositor {
    /// Starts it. `bell` rings for each picture, and when the window is gone.
    pub fn open(
        device: &ID3D11Device,
        target: Target,
        wish: Wish,
        bell: &Arc<Bell>,
    ) -> Result<Self> {
        let abilities = abilities();
        if !abilities.works {
            return Err(fail("this Windows cannot capture windows"));
        }
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = match target {
            Target::Window { handle, .. } => window_item(&interop, handle)?,
            // SAFETY: Windows checks the handle; a stale one is an error.
            Target::Screen(monitor) => unsafe {
                interop.CreateForMonitor(HMONITOR(monitor as *mut _))?
            },
        };
        let dxgi: IDXGIDevice = device.cast()?;
        // SAFETY: a live device.
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let gone = Arc::new(AtomicBool::new(false));
        let closed = {
            let (gone, bell) = (Arc::clone(&gone), Arc::clone(bell));
            item.Closed(&TypedEventHandler::new(move |_, _| {
                gone.store(true, Ordering::Release);
                bell.ring();
                Ok(())
            }))?
        };
        let mut c = Self {
            target,
            wish,
            abilities,
            device,
            item,
            closed,
            gone,
            bell: Arc::clone(bell),
            held: None,
            running: None,
        };
        c.start()?;
        Ok(c)
    }

    /// Windows hands pictures over from now on.
    pub fn start(&mut self) -> Result<()> {
        if self.running.is_some() || self.gone() {
            return Ok(());
        }
        let size = at_least_one(self.item.Size()?);
        // Free threaded: it needs no message loop here, and rings from a
        // thread of Windows'.
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &self.device,
            self.wish.format(),
            BUFFERS,
            size,
        )?;
        let session = pool.CreateCaptureSession(&self.item)?;
        if self.abilities.pointer {
            session.SetIsCursorCaptureEnabled(self.wish.cursor)?;
        }
        if self.abilities.no_border {
            // Refused, the border shows: a recording with one is better
            // than none.
            let _ = session.SetIsBorderRequired(false);
        }
        if self.abilities.rate {
            let _ = session.SetMinUpdateInterval(TimeSpan {
                Duration: self.wish.least,
            });
        }
        let bell = Arc::clone(&self.bell);
        let arrived = pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            bell.ring();
            Ok(())
        }))?;
        let running = Running {
            pool,
            session,
            arrived,
            size,
        };
        running.session.StartCapture()?;
        self.running = Some(running);
        Ok(())
    }

    /// Windows hands over nothing more, and nothing is held.
    pub fn stop(&mut self) {
        self.held = None;
        self.running = None;
    }

    /// The window was closed.
    pub fn gone(&self) -> bool {
        self.gone.load(Ordering::Acquire)
    }

    /// Takes the newest picture there is, without waiting. When the
    /// compositor drew it (100 ns, on the performance counter); `None` when
    /// there is no newer one.
    pub fn look(&mut self) -> Result<Option<i64>> {
        let Some(running) = &mut self.running else {
            return Ok(None);
        };
        let mut newest = None;
        // Only the last of those waiting is of use.
        while let Some(frame) = next(&running.pool)? {
            if let Some(old) = newest.replace(frame) {
                let _ = Direct3D11CaptureFrame::Close(&old);
            }
        }
        let Some(frame) = newest else {
            return Ok(None);
        };
        let at = frame.SystemRelativeTime()?.Duration;
        let content = at_least_one(frame.ContentSize()?);
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: the frame's surface is a texture of our device.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a live texture, a valid out pointer.
        unsafe { texture.GetDesc(&mut desc) };
        self.held = Some(Held {
            texture,
            // While the window grows the texture is still of the old size.
            content: (
                (content.Width as u32).min(desc.Width),
                (content.Height as u32).min(desc.Height),
            ),
            frame,
        });
        if (content.Width, content.Height) != (running.size.Width, running.size.Height) {
            // Pictures of the new size from here on; the one held stays.
            running
                .pool
                .Recreate(&self.device, self.wish.format(), BUFFERS, content)?;
            running.size = content;
        }
        // A clock ahead of ours would put a picture in the future.
        Ok(Some(at.min(qpc_100ns())))
    }

    /// The picture held, and which part of its texture it is.
    pub fn picture(&self) -> Option<(&ID3D11Texture2D, Area)> {
        let held = self.held.as_ref()?;
        let (w, h) = held.content;
        let area = match self.target {
            Target::Window {
                handle,
                inside: true,
            } => inside(handle).map_or(Area::whole(w, h), |a| a.within(w, h)),
            _ => Area::whole(w, h),
        };
        Some((&held.texture, area))
    }
}

/// The next picture waiting, if there is one. (Windows answers "none" with
/// nothing at all, which arrives here as an error that is no error.)
fn next(pool: &Direct3D11CaptureFramePool) -> Result<Option<Direct3D11CaptureFrame>> {
    match pool.TryGetNextFrame() {
        Ok(f) => Ok(Some(f)),
        Err(e) if e.code().is_ok() => Ok(None),
        Err(e) => Err(e),
    }
}

/// A window made small has no size; a pool needs one.
fn at_least_one(s: SizeInt32) -> SizeInt32 {
    SizeInt32 {
        Width: s.Width.max(1),
        Height: s.Height.max(1),
    }
}

/// What the program draws of its window, in the window's picture (which
/// begins at the visible edge of the window, not at the wider one Windows
/// keeps for grabbing it).
fn inside(handle: isize) -> Option<Area> {
    let hwnd = HWND(handle as *mut _);
    let mut frame = RECT::default();
    let mut client = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: valid out pointers of the sizes given; Windows checks the
    // window.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::from_mut(&mut frame).cast(),
            size_of::<RECT>() as u32,
        )
        .ok()?;
        GetClientRect(hwnd, &mut client).ok()?;
        ClientToScreen(hwnd, &mut origin).as_bool().then_some(())?;
    }
    let (w, h) = (client.right - client.left, client.bottom - client.top);
    (w > 0 && h > 0).then(|| {
        Area::new(
            origin.x - frame.left,
            origin.y - frame.top,
            w as u32,
            h as u32,
        )
    })
}
