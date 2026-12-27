//! BGRA to NV12 on the graphics card's video processor: one pass, from the
//! picture where it lies into the encoder's own texture.

use super::convert::{POOL, VIEWS};
use super::{fail, texture};
use crate::source::Area;
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

fn rect(a: Area) -> RECT {
    RECT {
        left: a.x,
        top: a.y,
        right: a.x + a.w as i32,
        bottom: a.y + a.h as i32,
    }
}

/// What depends on the size of the pictures coming in.
struct Processor {
    /// The size of the textures it was made for.
    size: (u32, u32),
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    outputs: Vec<ID3D11VideoProcessorOutputView>,
    /// The views of the textures pictures came in, which Windows uses in
    /// turn: by the texture, which each view keeps alive.
    inputs: Vec<(usize, ID3D11VideoProcessorInputView)>,
    /// What was shown where, as last told to the processor.
    placed: Option<(Area, Area)>,
}

pub struct Blit {
    vdev: ID3D11VideoDevice,
    vctx: ID3D11VideoContext,
    fps: u32,
    out: (u32, u32),
    pool: Vec<ID3D11Texture2D>,
    next: usize,
    processor: Option<Processor>,
    /// The kinds of pictures asked about, and whether it takes them.
    known: Vec<(DXGI_FORMAT, bool)>,
}

impl Blit {
    pub fn new(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        out: (u32, u32),
        fps: u32,
    ) -> Result<Self> {
        let pool = (0..POOL)
            .map(|_| {
                texture(
                    device,
                    out.0,
                    out.1,
                    DXGI_FORMAT_NV12,
                    D3D11_BIND_RENDER_TARGET.0 as u32,
                )
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            vdev: device.cast()?,
            vctx: ctx.cast()?,
            fps,
            out,
            pool,
            next: 0,
            processor: None,
            known: Vec::new(),
        })
    }

    /// Whether it takes pictures of this kind. BGRA it does everywhere.
    pub fn takes(&mut self, format: DXGI_FORMAT) -> bool {
        if format == DXGI_FORMAT_B8G8R8A8_UNORM {
            return true;
        }
        if let Some((_, takes)) = self.known.iter().find(|(f, _)| *f == format) {
            return *takes;
        }
        // Any size: it is the kind that is asked about.
        let input = D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 as u32;
        let takes = self.processor(self.out).is_ok_and(|p| {
            // SAFETY: a live processor's description.
            let says = unsafe { p.enumerator.CheckVideoProcessorFormat(format) };
            says.is_ok_and(|flags| flags & input != 0)
        });
        self.known.push((format, takes));
        takes
    }

    fn processor(&self, size: (u32, u32)) -> Result<Processor> {
        let rate = DXGI_RATIONAL {
            Numerator: self.fps,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: size.0,
            InputHeight: size.1,
            OutputFrameRate: rate,
            OutputWidth: self.out.0,
            OutputHeight: self.out.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let view = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        // SAFETY: set-up calls on a live device with valid descriptions.
        unsafe {
            let enumerator = self.vdev.CreateVideoProcessorEnumerator(&content)?;
            let processor = self.vdev.CreateVideoProcessor(&enumerator, 0)?;
            let mut outputs = Vec::with_capacity(self.pool.len());
            for t in &self.pool {
                let mut v = None;
                self.vdev
                    .CreateVideoProcessorOutputView(t, &enumerator, &view, Some(&mut v))?;
                outputs.push(v.ok_or_else(|| fail("no output view"))?);
            }
            // Full-range RGB in, studio-range BT.709 out: what players expect.
            self.vctx.VideoProcessorSetStreamColorSpace(
                &processor,
                0,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    _bitfield: 0, // RGB, full range
                },
            );
            self.vctx.VideoProcessorSetOutputColorSpace(
                &processor,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    // YCbCr_Matrix = 1 (BT.709), Nominal_Range = 1 (16-235).
                    _bitfield: (1 << 2) | (1 << 4),
                },
            );
            self.vctx
                .VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            // Around a picture of another shape: black.
            self.vctx.VideoProcessorSetOutputBackgroundColor(
                &processor,
                false,
                &D3D11_VIDEO_COLOR {
                    Anonymous: D3D11_VIDEO_COLOR_0 {
                        RGBA: D3D11_VIDEO_COLOR_RGBA {
                            R: 0.0,
                            G: 0.0,
                            B: 0.0,
                            A: 1.0,
                        },
                    },
                },
            );
            Ok(Processor {
                size,
                enumerator,
                processor,
                outputs,
                inputs: Vec::new(),
                placed: None,
            })
        }
    }

    /// Draws `from` of the picture into the next of the encoder's textures,
    /// at `to`.
    pub fn convert(
        &mut self,
        picture: &ID3D11Texture2D,
        from: Area,
        to: Area,
    ) -> Result<ID3D11Texture2D> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a live texture, a valid out pointer.
        unsafe { picture.GetDesc(&mut desc) };
        let size = (desc.Width, desc.Height);
        if self.processor.as_ref().is_none_or(|p| p.size != size) {
            self.processor = Some(self.processor(size)?);
        }
        let Some(p) = &mut self.processor else {
            return Err(fail("no video processor"));
        };
        if p.placed != Some((from, to)) {
            // SAFETY: a live processor and rectangles that outlive the calls.
            unsafe {
                self.vctx.VideoProcessorSetStreamSourceRect(
                    &p.processor,
                    0,
                    true,
                    Some(&rect(from)),
                );
                self.vctx
                    .VideoProcessorSetStreamDestRect(&p.processor, 0, true, Some(&rect(to)));
            }
            p.placed = Some((from, to));
        }
        let key = picture.as_raw() as usize;
        let input = match p.inputs.iter().find(|(k, _)| *k == key) {
            Some((_, v)) => v.clone(),
            None => {
                let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV {
                            MipSlice: 0,
                            ArraySlice: 0,
                        },
                    },
                };
                let mut v = None;
                // SAFETY: a texture of this device and a valid description.
                unsafe {
                    self.vdev.CreateVideoProcessorInputView(
                        picture,
                        &p.enumerator,
                        &desc,
                        Some(&mut v),
                    )?;
                }
                let v = v.ok_or_else(|| fail("no input view"))?;
                if p.inputs.len() >= VIEWS {
                    p.inputs.clear();
                }
                p.inputs.push((key, v.clone()));
                v
            }
        };
        let i = self.next;
        self.next = (self.next + 1) % self.pool.len();
        let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            OutputIndex: 0,
            InputFrameOrField: 0,
            PastFrames: 0,
            FutureFrames: 0,
            ppPastSurfaces: std::ptr::null_mut(),
            pInputSurface: ManuallyDrop::new(Some(input)),
            ppFutureSurfaces: std::ptr::null_mut(),
            ppPastSurfacesRight: std::ptr::null_mut(),
            pInputSurfaceRight: ManuallyDrop::new(None),
            ppFutureSurfacesRight: std::ptr::null_mut(),
        }];
        // SAFETY: the views belong to this processor's device.
        let r = unsafe {
            self.vctx
                .VideoProcessorBlt(&p.processor, &p.outputs[i], 0, &streams)
        };
        // SAFETY: the view put in above is dropped once.
        unsafe { ManuallyDrop::drop(&mut streams[0].pInputSurface) };
        r?;
        Ok(self.pool[i].clone())
    }

    /// Lets go of the textures pictures came in: nothing comes for a while,
    /// or what is captured changed.
    pub fn forget(&mut self) {
        self.processor = None;
    }
}
