//! Whether two pictures of a screen are the same (`05` C1): the compositor
//! hands over a picture each time a program draws, also when it draws what
//! was there. The graphics card adds the picture up into 16 × 16 numbers,
//! one for each cell of it, and only those are read.
//!
//! They are sums over every pixel, its place and all of its colour, not
//! averages: one letter typed in a cell of 14,000 pixels would not change
//! an average.

use super::fail;
use crate::source::Area;
use std::time::{Duration, Instant};
use windows::core::{s, Result, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;

/// Cells a side.
const SIDE: u32 = 16;
const CELLS: usize = (SIDE * SIDE) as usize;

/// A picture's numbers.
pub type Print = [u32; CELLS];

const SHADER: &str = "
Texture2D<float4> picture : register(t0);
RWStructuredBuffer<uint> cells : register(u0);
cbuffer Where : register(b0) { uint2 from; uint2 size; uint light; };

[numthreads(8, 8, 1)]
void main(uint3 group : SV_GroupID, uint3 inner : SV_GroupThreadID) {
    uint2 begin = group.xy * size / 16;
    uint2 end = (group.xy + 1) * size / 16;
    uint sum = 0;
    for (uint y = begin.y + inner.y; y < end.y; y += 8) {
        for (uint x = begin.x + inner.x; x < end.x; x += 8) {
            // An ordinary colour is whole in eight bits, light in sixteen.
            float3 rgb = picture.Load(int3(from + uint2(x, y), 0)).rgb;
            uint3 c = light ? f32tof16(rgb) : (uint3)(rgb * 255.0 + 0.5);
            uint pixel = light ? (c.r | (c.g << 16)) ^ (c.b * 40503u)
                               : c.r | (c.g << 8) | (c.b << 16);
            uint place = (x * 73856093u) ^ (y * 19349663u);
            // Odd, so that no colour is lost in the product.
            sum += (pixel + 1) * (place * 2654435761u | 1u);
        }
    }
    InterlockedAdd(cells[group.y * 16 + group.x], sum);
}
";

pub struct Still {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    shader: ID3D11ComputeShader,
    place: ID3D11Buffer,
    cells: ID3D11Buffer,
    cells_view: ID3D11UnorderedAccessView,
    read: ID3D11Buffer,
}

fn buffer(
    device: &ID3D11Device,
    bytes: usize,
    usage: D3D11_USAGE,
    bind: i32,
    cpu: i32,
    misc: i32,
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes as u32,
        Usage: usage,
        BindFlags: bind as u32,
        CPUAccessFlags: cpu as u32,
        MiscFlags: misc as u32,
        StructureByteStride: if misc == 0 { 0 } else { 4 },
    };
    let mut b = None;
    // SAFETY: a valid description and out pointer.
    unsafe { device.CreateBuffer(&desc, None, Some(&mut b))? };
    b.ok_or_else(|| fail("no buffer"))
}

fn compiled() -> Result<ID3DBlob> {
    let mut code = None;
    let mut errors = None;
    // SAFETY: the source is passed with its length; valid out pointers.
    unsafe {
        D3DCompile(
            SHADER.as_ptr().cast(),
            SHADER.len(),
            PCSTR::null(),
            None,
            None,
            s!("main"),
            s!("cs_5_0"),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )?;
    }
    code.ok_or_else(|| fail("no shader"))
}

impl Still {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Result<Self> {
        let code = compiled()?;
        // SAFETY: the blob's own memory, alive for the call.
        let bytes = unsafe {
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
        };
        let mut shader = None;
        // SAFETY: compiled code and a valid out pointer.
        unsafe { device.CreateComputeShader(bytes, None, Some(&mut shader))? };
        let size = CELLS * 4;
        let cells = buffer(
            device,
            size,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_UNORDERED_ACCESS.0,
            0,
            D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0,
        )?;
        let mut view = None;
        // SAFETY: a structured buffer made for it.
        unsafe { device.CreateUnorderedAccessView(&cells, None, Some(&mut view))? };
        Ok(Self {
            place: buffer(
                device,
                32,
                D3D11_USAGE_DEFAULT,
                D3D11_BIND_CONSTANT_BUFFER.0,
                0,
                0,
            )?,
            read: buffer(
                device,
                size,
                D3D11_USAGE_STAGING,
                0,
                D3D11_CPU_ACCESS_READ.0,
                0,
            )?,
            shader: shader.ok_or_else(|| fail("no shader"))?,
            cells,
            cells_view: view.ok_or_else(|| fail("no view"))?,
            device: device.clone(),
            ctx: ctx.clone(),
        })
    }

    /// The numbers of a part of a picture. `None` when the graphics card
    /// has no answer within `patience`: it is busy, and a recording does
    /// not wait for this.
    pub fn print(
        &self,
        picture: &ID3D11Texture2D,
        area: Area,
        patience: Duration,
    ) -> Result<Option<Print>> {
        // SAFETY: resources of one device; what is bound is unbound before
        // the picture goes back to Windows.
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            picture.GetDesc(&mut desc);
            let light = desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT;
            let place = [
                area.x as u32,
                area.y as u32,
                area.w,
                area.h,
                light.into(),
                0,
                0,
                0,
            ];
            let mut view = None;
            self.device
                .CreateShaderResourceView(picture, None, Some(&mut view))?;
            self.ctx
                .UpdateSubresource(&self.place, 0, None, place.as_ptr().cast(), 0, 0);
            self.ctx
                .ClearUnorderedAccessViewUint(&self.cells_view, &[0; 4]);
            self.ctx.CSSetShader(&self.shader, None);
            self.ctx
                .CSSetConstantBuffers(0, Some(&[Some(self.place.clone())]));
            self.ctx.CSSetShaderResources(0, Some(&[view]));
            let cells = Some(self.cells_view.clone());
            self.ctx.CSSetUnorderedAccessViews(0, 1, Some(&cells), None);
            self.ctx.Dispatch(SIDE, SIDE, 1);
            self.ctx.CSSetShaderResources(0, Some(&[None]));
            self.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            self.ctx.CopyResource(&self.read, &self.cells);
            self.ctx.Flush();
        }
        let until = Instant::now() + patience;
        loop {
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: a staging buffer, unmapped below.
            let r = unsafe {
                self.ctx.Map(
                    &self.read,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut map),
                )
            };
            match r {
                Ok(()) => {
                    // SAFETY: the buffer holds exactly one `Print`.
                    let p = unsafe { map.pData.cast::<Print>().read_unaligned() };
                    // SAFETY: mapped above.
                    unsafe { self.ctx.Unmap(&self.read, 0) };
                    return Ok(Some(p));
                }
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                    if Instant::now() >= until {
                        return Ok(None);
                    }
                    std::thread::sleep(Duration::from_micros(200));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{on_the_processor, texture};
    use super::*;

    const W: usize = 640;
    const H: usize = 360;

    /// The numbers of a picture, `edit` made to it, seen through `area`.
    fn of(still: &Still, area: Area, edit: impl Fn(&mut [u32])) -> Print {
        let mut px: Vec<u32> = (0..W * H)
            .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(2_654_435_761) >> 8)
            .collect();
        edit(&mut px);
        let t = texture(
            &still.device,
            W as u32,
            H as u32,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
        )
        .unwrap();
        // SAFETY: the pixels are exactly the texture's.
        unsafe {
            still
                .ctx
                .UpdateSubresource(&t, 0, None, px.as_ptr().cast(), W as u32 * 4, 0);
        }
        still
            .print(&t, area, Duration::from_secs(5))
            .unwrap()
            .expect("the software renderer answers")
    }

    #[test]
    fn light_one_step_off_is_another_picture_too() {
        let (d, c) = on_the_processor();
        let still = Still::new(&d, &c).unwrap();
        // Half floats: 12.5 is 0x4A40, the next one 0x4A41.
        let of = |edit: Option<usize>| {
            let mut px = vec![0x4A40u16; 64 * 64 * 4];
            if let Some(i) = edit {
                px[i] += 1;
            }
            let t = texture(
                &d,
                64,
                64,
                DXGI_FORMAT_R16G16B16A16_FLOAT,
                D3D11_BIND_SHADER_RESOURCE.0 as u32,
            )
            .unwrap();
            // SAFETY: the pixels are exactly the texture's.
            unsafe { c.UpdateSubresource(&t, 0, None, px.as_ptr().cast(), 64 * 8, 0) };
            still
                .print(&t, Area::whole(64, 64), Duration::from_secs(5))
                .unwrap()
                .unwrap()
        };
        let first = of(None);
        assert_eq!(first, of(None));
        for colour in 0..3 {
            assert_ne!(first, of(Some(64 * 4 * 30 + 4 * 11 + colour)));
        }
    }

    #[test]
    fn one_pixel_a_shade_off_is_another_picture_and_the_same_one_is_not() {
        let (d, c) = on_the_processor();
        let still = Still::new(&d, &c).unwrap();
        let all = Area::whole(W as u32, H as u32);
        let first = of(&still, all, |_| {});
        assert_eq!(first, of(&still, all, |_| {}));
        for (at, colour) in [(0, 1), (W * H - 1, 0x100), (W * 200 + 301, 0x1_0000)] {
            let other = of(&still, all, |px| px[at] ^= colour);
            assert_ne!(first, other);
            // In its own cell only.
            assert_eq!(first.iter().zip(&other).filter(|(a, b)| a != b).count(), 1);
        }
        // Two pixels changing places.
        let swapped = of(&still, all, |px| px.swap(W * 100 + 5, W * 100 + 6));
        assert_ne!(first, swapped);
    }

    #[test]
    fn what_is_outside_the_part_captured_does_not_count() {
        let (d, c) = on_the_processor();
        let still = Still::new(&d, &c).unwrap();
        let part = Area::new(100, 50, 200, 130);
        let first = of(&still, part, |_| {});
        assert_eq!(first, of(&still, part, |px| px[W * 49 + 150] ^= 0xFF));
        assert_eq!(first, of(&still, part, |px| px[W * 100 + 300] ^= 0xFF));
        assert_ne!(first, of(&still, part, |px| px[W * 50 + 100] ^= 0xFF));
        assert_ne!(first, of(&still, part, |px| px[W * 179 + 299] ^= 0xFF));
    }
}
