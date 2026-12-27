//! A screen through DXGI's desktop duplication, as 0.1.0 did it: for a
//! Windows whose own capture puts a coloured border around the screen
//! (`05` C1, "legacy"). The pointer is drawn in here, which costs a copy.

use super::{fail, qpc_to_100ns, texture};
use crate::source::Area;
use std::time::Duration;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

pub struct Duplication {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    output: IDXGIOutput1,
    dup: Option<IDXGIOutputDuplication>,
    cursor: bool,
    /// The screen's place on the desktop, for the pointer's.
    origin: (i32, i32),
    /// The latest picture, kept between new ones, and the same one with
    /// the pointer drawn on it.
    textures: Option<Textures>,
    /// The last pointer's hot spot (the pointer, then its offset).
    hotspot: Option<(isize, i32, i32)>,
    /// The pointer was on this screen at the last look.
    pointer_shown: bool,
    /// The picture to show is the one with the pointer.
    composed: bool,
}

struct Textures {
    size: (u32, u32),
    latest: ID3D11Texture2D,
    composed: ID3D11Texture2D,
}

impl Textures {
    fn new(device: &ID3D11Device, w: u32, h: u32) -> Result<Self> {
        let bind = D3D11_BIND_RENDER_TARGET.0 as u32 | D3D11_BIND_SHADER_RESOURCE.0 as u32;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind,
            CPUAccessFlags: 0,
            // GDI draws the pointer onto it.
            MiscFlags: D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32,
        };
        let mut composed = None;
        // SAFETY: a valid description and out pointer.
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut composed))? };
        Ok(Self {
            size: (w, h),
            latest: texture(device, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, bind)?,
            composed: composed.ok_or_else(|| fail("no texture"))?,
        })
    }
}

impl Duplication {
    /// Starts it for the screen with this name.
    pub fn open(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        output: IDXGIOutput1,
        origin: (i32, i32),
        cursor: bool,
    ) -> Result<Self> {
        let mut d = Self {
            device: device.clone(),
            ctx: ctx.clone(),
            output,
            dup: None,
            cursor,
            origin,
            textures: None,
            hotspot: None,
            pointer_shown: false,
            composed: false,
        };
        d.start()?;
        Ok(d)
    }

    /// Windows hands nothing over now: a UAC prompt, a mode change, or the
    /// screen is gone.
    pub fn is_lost(&self) -> bool {
        self.dup.is_none()
    }

    pub fn start(&mut self) -> Result<()> {
        if self.dup.is_none() {
            // SAFETY: the output and device are live.
            self.dup = Some(unsafe { self.output.DuplicateOutput(&self.device)? });
        }
        Ok(())
    }

    /// Windows keeps no pictures for us any more.
    pub fn stop(&mut self) {
        self.dup = None;
    }

    /// Waits up to `ms` for a new picture. When it was shown (100 ns, on
    /// the performance counter); `None` when nothing the video would show
    /// came: no new picture and no move of a pointer that is drawn.
    pub fn look(&mut self, ms: u32) -> Result<Option<i64>> {
        if self.dup.is_none() && self.start().is_err() {
            // Lost (a UAC prompt, a mode change) and not back yet.
            std::thread::sleep(Duration::from_millis(u64::from(ms.min(50))));
            return Ok(None);
        }
        let Some(dup) = &self.dup else {
            return Ok(None);
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        // SAFETY: valid out pointers; the frame is released below.
        match unsafe { dup.AcquireNextFrame(ms, &mut info, &mut resource) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                self.dup = None;
                return Ok(None);
            }
            Err(e) => return Err(e),
        }
        let mut at = 0;
        let mut kept = Ok(());
        if let (true, Some(r)) = (info.LastPresentTime != 0, &resource) {
            kept = r.cast().and_then(|t| self.keep(&t));
            at = info.LastPresentTime;
        }
        if let Some(dup) = &self.dup {
            // SAFETY: acquired above.
            let _ = unsafe { dup.ReleaseFrame() };
        }
        kept?;
        if self.cursor && info.LastMouseUpdateTime != 0 {
            let shown = info.PointerPosition.Visible.as_bool();
            // Shown and moved, or just hidden.
            if shown || self.pointer_shown {
                at = at.max(info.LastMouseUpdateTime);
            }
            self.pointer_shown = shown;
        }
        if at == 0 || self.textures.is_none() {
            return Ok(None);
        }
        self.composed = self.cursor && self.compose();
        Ok(Some(qpc_to_100ns(at)))
    }

    fn keep(&mut self, picture: &ID3D11Texture2D) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a live texture, a valid out pointer.
        unsafe { picture.GetDesc(&mut desc) };
        let size = (desc.Width, desc.Height);
        // The first one, or the screen has another size now.
        if self.textures.as_ref().is_none_or(|t| t.size != size) {
            self.textures = Some(Textures::new(&self.device, size.0, size.1)?);
        }
        if let Some(t) = &self.textures {
            // SAFETY: both textures are the same size and format.
            unsafe { self.ctx.CopyResource(&t.latest, picture) };
        }
        Ok(())
    }

    /// Draws the pointer on a copy of the latest picture. False when there
    /// is none to draw (hidden, as games do, or off this screen).
    fn compose(&mut self) -> bool {
        use windows::Win32::Graphics::Gdi::DeleteObject;
        use windows::Win32::UI::WindowsAndMessaging::{
            DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, ICONINFO,
        };
        let Some(t) = &self.textures else {
            return false;
        };
        // SAFETY: same-size textures of one device; the DC is released
        // before the texture is used again; GDI bitmaps from GetIconInfo
        // are deleted.
        unsafe {
            let mut info = CURSORINFO {
                cbSize: size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            if GetCursorInfo(&mut info).is_err() || info.flags.0 & CURSOR_SHOWING.0 == 0 {
                return false;
            }
            let id = info.hCursor.0 as isize;
            let (hx, hy) = match self.hotspot {
                Some((c, x, y)) if c == id => (x, y),
                _ => {
                    let mut ii = ICONINFO::default();
                    let hs = if GetIconInfo(info.hCursor.into(), &mut ii).is_ok() {
                        for b in [ii.hbmMask, ii.hbmColor] {
                            if !b.is_invalid() {
                                let _ = DeleteObject(b.into());
                            }
                        }
                        (ii.xHotspot as i32, ii.yHotspot as i32)
                    } else {
                        (0, 0)
                    };
                    self.hotspot = Some((id, hs.0, hs.1));
                    hs
                }
            };
            let x = info.ptScreenPos.x - self.origin.0 - hx;
            let y = info.ptScreenPos.y - self.origin.1 - hy;
            if x < -64 || y < -64 || x > t.size.0 as i32 || y > t.size.1 as i32 {
                return false;
            }
            let Ok(surface) = t.composed.cast::<IDXGISurface1>() else {
                return false;
            };
            self.ctx.CopyResource(&t.composed, &t.latest);
            if let Ok(hdc) = surface.GetDC(false) {
                let _ = DrawIconEx(hdc, x, y, info.hCursor.into(), 0, 0, 0, None, DI_NORMAL);
                let _ = surface.ReleaseDC(None);
            }
            true
        }
    }

    pub fn picture(&self) -> Option<(&ID3D11Texture2D, Area)> {
        let t = self.textures.as_ref()?;
        let shown = if self.composed {
            &t.composed
        } else {
            &t.latest
        };
        Some((shown, Area::whole(t.size.0, t.size.1)))
    }
}
