//! Direct3D 11's pictures, copied in the game's own order of drawing.

use vanta_inside::page::{Page, Why, SLOTS};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIResource1, IDXGISwapChain, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE,
};

use super::{plain, Shape};
use crate::line::handle;

/// A handle to a texture, closed with it.
pub struct Share(pub HANDLE);

// SAFETY: a handle may be used and closed from any thread.
unsafe impl Send for Share {}

impl Drop for Share {
    fn drop(&mut self) {
        // SAFETY: made with the texture, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub struct Kit {
    ctx: ID3D11DeviceContext4,
    drawn: ID3D11Fence,
    read: ID3D11Fence,
    textures: Vec<ID3D11Texture2D>,
    _shares: Vec<Share>,
    /// The game's pictures have several samples a pixel, in this format.
    samples: Option<DXGI_FORMAT>,
}

impl Kit {
    /// `None` when the swap chain is not of Direct3D 11.
    pub fn new(chain: &IDXGISwapChain, shape: &Shape, page: &Page) -> Result<Option<Self>, Why> {
        // SAFETY: a live swap chain; asked for what it may not have.
        let Ok(device) = (unsafe { chain.GetDevice::<ID3D11Device>() }) else {
            return Ok(None);
        };
        let format = plain(shape.format).ok_or(Why::Kind)?;
        let samples = (shape.samples > 1).then_some(format);
        if samples.is_some() && format != shape.format {
            return Err(Why::Kind);
        }
        let made = Self::make(&device, shape.size, format, samples, page);
        made.map(Some).map_err(|_| Why::Failed)
    }

    fn make(
        device: &ID3D11Device,
        (w, h): (u32, u32),
        format: DXGI_FORMAT,
        samples: Option<DXGI_FORMAT>,
        page: &Page,
    ) -> windows::core::Result<Self> {
        let device: ID3D11Device5 = device.cast()?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
        };
        let (mut textures, mut shares) = (Vec::new(), Vec::new());
        let mut names = [0u64; SLOTS];
        for name in &mut names {
            let mut texture = None;
            // SAFETY: valid descriptions and out slots; the handle is closed
            // with the kit.
            unsafe {
                device.CreateTexture2D(&raw const desc, None, Some(&raw mut texture))?;
                let texture = texture.ok_or(windows::Win32::Foundation::E_FAIL)?;
                let all = DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0;
                let resource: IDXGIResource1 = texture.cast()?;
                let share = Share(resource.CreateSharedHandle(None, all, PCWSTR::null())?);
                *name = share.0 .0 as usize as u64;
                shares.push(share);
                textures.push(texture);
            }
        }
        // SAFETY: a live device, and handles the recorder gave this process.
        let (ctx, drawn, read) = unsafe {
            let (mut drawn, mut read) = (None::<ID3D11Fence>, None::<ID3D11Fence>);
            device.OpenSharedFence(handle(&page.drawn), &raw mut drawn)?;
            device.OpenSharedFence(handle(&page.read), &raw mut read)?;
            (device.GetImmediateContext()?.cast()?, drawn, read)
        };
        let none = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
        let kit = Self {
            ctx,
            drawn: drawn.ok_or_else(none)?,
            read: read.ok_or_else(none)?,
            textures,
            _shares: shares,
            samples,
        };
        page.renew((w, h), names);
        Ok(kit)
    }

    /// How far the card has drawn, and the recorder read.
    pub fn counts(&self) -> (u64, u64) {
        // SAFETY: live fences.
        unsafe {
            (
                self.drawn.GetCompletedValue(),
                self.read.GetCompletedValue(),
            )
        }
    }

    pub fn copy(&self, chain: &IDXGISwapChain, slot: usize, number: u64) -> Result<(), Why> {
        let to = self.textures.get(slot).ok_or(Why::Failed)?;
        // SAFETY: the game's own thread, in its own call; the first buffer
        // is always the one about to be shown. What it draws with is not
        // changed by a copy.
        unsafe {
            let back: ID3D11Texture2D = chain.GetBuffer(0).map_err(|_| Why::Failed)?;
            match self.samples {
                Some(format) => self.ctx.ResolveSubresource(to, 0, &back, 0, format),
                None => self.ctx.CopyResource(to, &back),
            }
            self.ctx
                .Signal(&self.drawn, number)
                .map_err(|_| Why::Failed)
        }
    }
}
