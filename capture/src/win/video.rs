//! The video side: the screen through DXGI desktop duplication, converted
//! to NV12 on the graphics card (D3D11 video processor) and encoded to
//! H.264 by the card's own encoder (a Media Foundation hardware MFT:
//! NVENC, AMF or Quick Sync). Frames never leave the graphics card until
//! they are encoded.

use super::{fail, qpc_100ns};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;
use windows::core::{Interface, Result, GUID};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;

/// What the video side is asked to do.
pub struct VideoOptions {
    pub monitor: usize,
    pub fps: u32,
    /// Bits per pixel per frame; the bitrate follows the size.
    pub bits_per_pixel: f64,
    /// Outputs taller than this are scaled down (0 = never).
    pub max_height: u32,
    /// The mouse pointer drawn in (screen duplication leaves it out).
    pub cursor: bool,
}

/// One encoded frame.
pub struct Packet {
    pub time: i64,
    pub key: bool,
    pub data: Vec<u8>,
}

/// A request from the main thread, served between frames.
pub enum VideoRequest {
    /// The current picture as BGRA rows (width, height, pixels).
    Screenshot(std::sync::mpsc::Sender<(u32, u32, Vec<u8>)>),
    /// The next frame is a key frame (a recording starts on it).
    KeyFrame,
}

struct Screen {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    output: IDXGIOutput1,
    dup: Option<IDXGIOutputDuplication>,
    width: u32,
    height: u32,
    /// The latest picture, kept between new frames.
    latest: ID3D11Texture2D,
    /// The picture as encoded: the latest one with the pointer drawn on.
    composed: ID3D11Texture2D,
    /// The screen's top-left on the desktop, for the pointer's position.
    origin: (i32, i32),
    /// The last pointer's hot spot (the pointer, then its offset).
    hotspot: Option<(isize, i32, i32)>,
}

impl Screen {
    fn open(monitor: usize) -> Result<Self> {
        // SAFETY: plain DXGI/D3D11 set-up calls; every object is owned here.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut found = None;
            let mut n = 0usize;
            let mut a = 0;
            'adapters: while let Ok(adapter) = factory.EnumAdapters1(a) {
                let mut o = 0;
                while let Ok(output) = adapter.EnumOutputs(o) {
                    let desc = output.GetDesc()?;
                    if desc.AttachedToDesktop.as_bool() {
                        // Monitor 0 is the primary (the one at 0,0).
                        let primary =
                            desc.DesktopCoordinates.left == 0 && desc.DesktopCoordinates.top == 0;
                        let index = if primary { 0 } else { n + 1 };
                        if !primary {
                            n += 1;
                        }
                        if index == monitor || (found.is_none() && primary) {
                            found = Some((adapter.clone(), output.clone(), desc));
                            if index == monitor {
                                break 'adapters;
                            }
                        }
                    }
                    o += 1;
                }
                a += 1;
            }
            let (adapter, output, desc) = found.ok_or_else(|| fail("no screen to capture"))?;
            let mut device = None;
            let mut ctx = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
            let device: ID3D11Device = device.ok_or_else(|| fail("no device"))?;
            let ctx: ID3D11DeviceContext = ctx.ok_or_else(|| fail("no context"))?;
            // The encoder uses the device from its own threads.
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            let RECT {
                left,
                top,
                right,
                bottom,
            } = desc.DesktopCoordinates;
            let (width, height) = ((right - left) as u32, (bottom - top) as u32);
            let latest = texture(
                &device,
                width,
                height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                D3D11_BIND_RENDER_TARGET.0 as u32 | D3D11_BIND_SHADER_RESOURCE.0 as u32,
            )?;
            let composed = {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32
                        | D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: 0,
                    // GDI draws the pointer onto it.
                    MiscFlags: D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32,
                };
                let mut t = None;
                device.CreateTexture2D(&desc, None, Some(&mut t))?;
                t.ok_or_else(|| fail("no texture"))?
            };
            let output: IDXGIOutput1 = output.cast()?;
            let mut screen = Self {
                device,
                ctx,
                output,
                dup: None,
                width,
                height,
                latest,
                composed,
                origin: (left, top),
                hotspot: None,
            };
            screen.duplicate()?;
            Ok(screen)
        }
    }

    fn duplicate(&mut self) -> Result<()> {
        self.dup = None;
        // SAFETY: the output and device are live.
        self.dup = Some(unsafe { self.output.DuplicateOutput(&self.device)? });
        Ok(())
    }

    /// Waits up to `ms` for a new picture and keeps it in `latest`.
    /// Returns false when nothing new came.
    fn grab(&mut self, ms: u32) -> Result<bool> {
        if self.dup.is_none() {
            // Lost (a UAC prompt, a mode change): try again.
            if self.duplicate().is_err() {
                std::thread::sleep(Duration::from_millis(u64::from(ms.min(50))));
                return Ok(false);
            }
        }
        let Some(dup) = &self.dup else {
            return Ok(false);
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        // SAFETY: valid out pointers; the frame is released below.
        let got = unsafe { dup.AcquireNextFrame(ms, &mut info, &mut resource) };
        match got {
            Ok(()) => {
                let new = info.LastPresentTime != 0;
                if let (true, Some(res)) = (new, &resource) {
                    let tex: ID3D11Texture2D = res.cast()?;
                    // SAFETY: both textures are the same size and format.
                    unsafe { self.ctx.CopyResource(&self.latest, &tex) };
                }
                // SAFETY: acquired above.
                unsafe {
                    let _ = dup.ReleaseFrame();
                }
                Ok(new)
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => Ok(false),
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                self.dup = None;
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// The picture to encode: the latest one, with the pointer when asked.
    fn compose(&mut self, cursor: bool) {
        use windows::Win32::Graphics::Gdi::DeleteObject;
        use windows::Win32::UI::WindowsAndMessaging::{
            DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, ICONINFO,
        };
        // SAFETY: same-size textures of one device; the DC is released
        // before the texture is used again; GDI bitmaps from GetIconInfo
        // are deleted.
        unsafe {
            self.ctx.CopyResource(&self.composed, &self.latest);
            if !cursor {
                return;
            }
            let mut info = CURSORINFO {
                cbSize: std::mem::size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            if GetCursorInfo(&mut info).is_err() || info.flags.0 & CURSOR_SHOWING.0 == 0 {
                return;
            }
            let id = info.hCursor.0 as isize;
            let (hx, hy) = match self.hotspot {
                Some((c, x, y)) if c == id => (x, y),
                _ => {
                    let mut ii = ICONINFO::default();
                    let hs = if GetIconInfo(info.hCursor.into(), &mut ii).is_ok() {
                        if !ii.hbmMask.is_invalid() {
                            let _ = DeleteObject(ii.hbmMask.into());
                        }
                        if !ii.hbmColor.is_invalid() {
                            let _ = DeleteObject(ii.hbmColor.into());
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
            if x < -64 || y < -64 || x > self.width as i32 || y > self.height as i32 {
                return;
            }
            let Ok(surface) = self.composed.cast::<IDXGISurface1>() else {
                return;
            };
            if let Ok(hdc) = surface.GetDC(false) {
                let _ = DrawIconEx(hdc, x, y, info.hCursor.into(), 0, 0, 0, None, DI_NORMAL);
                let _ = surface.ReleaseDC(None);
            }
        }
    }

    /// The latest picture as BGRA rows.
    fn pixels(&self) -> Result<Vec<u8>> {
        // SAFETY: a staging copy, mapped for reading and unmapped.
        unsafe {
            let staging = {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: self.width,
                    Height: self.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut t = None;
                self.device.CreateTexture2D(&desc, None, Some(&mut t))?;
                t.ok_or_else(|| fail("no staging texture"))?
            };
            self.ctx.CopyResource(&staging, &self.latest);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let row = self.width as usize * 4;
            let mut out = Vec::with_capacity(row * self.height as usize);
            for y in 0..self.height as usize {
                let src = std::slice::from_raw_parts(
                    map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                    row,
                );
                out.extend_from_slice(src);
            }
            self.ctx.Unmap(&staging, 0);
            // Opaque: the desktop's alpha is not meant to be seen.
            for px in out.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            Ok(out)
        }
    }
}

fn texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    bind: u32,
) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut t = None;
    // SAFETY: a valid description and out pointer.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut t))? };
    t.ok_or_else(|| fail("no texture"))
}

/// BGRA → NV12 (and scaling) on the graphics card.
struct Converter {
    vctx: ID3D11VideoContext,
    processor: ID3D11VideoProcessor,
    input: ID3D11VideoProcessorInputView,
    /// Encoder input textures, used in turn (the encoder may still hold
    /// the last few).
    pool: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    next: usize,
}

impl Converter {
    fn new(screen: &Screen, out_w: u32, out_h: u32, fps: u32) -> Result<Self> {
        // SAFETY: video processor set-up on a live device.
        unsafe {
            let vdev: ID3D11VideoDevice = screen.device.cast()?;
            let vctx: ID3D11VideoContext = screen.ctx.cast()?;
            let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL {
                    Numerator: fps,
                    Denominator: 1,
                },
                InputWidth: screen.width,
                InputHeight: screen.height,
                OutputFrameRate: DXGI_RATIONAL {
                    Numerator: fps,
                    Denominator: 1,
                },
                OutputWidth: out_w,
                OutputHeight: out_h,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            };
            let enumerator = vdev.CreateVideoProcessorEnumerator(&content)?;
            let processor = vdev.CreateVideoProcessor(&enumerator, 0)?;
            let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            };
            let mut input = None;
            vdev.CreateVideoProcessorInputView(
                &screen.composed,
                &enumerator,
                &in_desc,
                Some(&mut input),
            )?;
            let input = input.ok_or_else(|| fail("no input view"))?;
            let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            let mut pool = Vec::new();
            for _ in 0..8 {
                let tex = texture(
                    &screen.device,
                    out_w,
                    out_h,
                    DXGI_FORMAT_NV12,
                    D3D11_BIND_RENDER_TARGET.0 as u32,
                )?;
                let mut view = None;
                vdev.CreateVideoProcessorOutputView(&tex, &enumerator, &out_desc, Some(&mut view))?;
                pool.push((tex, view.ok_or_else(|| fail("no output view"))?));
            }
            // Full-range RGB in, studio-range BT.709 out: what players expect.
            vctx.VideoProcessorSetStreamColorSpace(
                &processor,
                0,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    _bitfield: 0, // RGB, full range
                },
            );
            vctx.VideoProcessorSetOutputColorSpace(
                &processor,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    // YCbCr_Matrix = 1 (BT.709), Nominal_Range = 1 (16-235).
                    _bitfield: (1 << 2) | (1 << 4),
                },
            );
            vctx.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            Ok(Self {
                vctx,
                processor,
                input,
                pool,
                next: 0,
            })
        }
    }

    /// Converts the screen's latest picture into the next pool texture.
    fn convert(&mut self) -> Result<ID3D11Texture2D> {
        let (tex, view) = &self.pool[self.next];
        self.next = (self.next + 1) % self.pool.len();
        let stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            OutputIndex: 0,
            InputFrameOrField: 0,
            PastFrames: 0,
            FutureFrames: 0,
            ppPastSurfaces: std::ptr::null_mut(),
            pInputSurface: ManuallyDrop::new(Some(self.input.clone())),
            ppFutureSurfaces: std::ptr::null_mut(),
            ppPastSurfacesRight: std::ptr::null_mut(),
            pInputSurfaceRight: ManuallyDrop::new(None),
            ppFutureSurfacesRight: std::ptr::null_mut(),
        };
        let mut streams = [stream];
        // SAFETY: the views belong to this processor's device.
        let r = unsafe {
            self.vctx
                .VideoProcessorBlt(&self.processor, view, 0, &streams)
        };
        // SAFETY: the clone put in above is dropped once.
        unsafe { ManuallyDrop::drop(&mut streams[0].pInputSurface) };
        r?;
        Ok(tex.clone())
    }
}

/// The H.264 encoder.
struct Encoder {
    mft: IMFTransform,
    events: IMFMediaEventGenerator,
    codec: Option<ICodecAPI>,
    /// The output samples are the encoder's own (hardware MFTs give them).
    provides: bool,
    out_size: u32,
}

fn set_size(t: &IMFMediaType, key: &GUID, hi: u32, lo: u32) -> Result<()> {
    // SAFETY: a live media type.
    unsafe { t.SetUINT64(key, (u64::from(hi) << 32) | u64::from(lo)) }
}

impl Encoder {
    fn new(device: &ID3D11Device, w: u32, h: u32, fps: u32, bitrate: u32) -> Result<Self> {
        // SAFETY: Media Foundation set-up; every object is owned here.
        unsafe {
            let input = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_NV12,
            };
            let output = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_H264,
            };
            let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count = 0u32;
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                Some(&input),
                Some(&output),
                &mut list,
                &mut count,
            )?;
            let activates: Vec<Option<IMFActivate>> = (0..count as usize)
                .map(|i| std::ptr::read(list.add(i)))
                .collect();
            CoTaskMemFree(Some(list.cast()));
            let mut last_err = fail("no hardware H.264 encoder");
            for activate in activates.into_iter().flatten() {
                match Self::open(&activate, device, w, h, fps, bitrate) {
                    Ok(enc) => return Ok(enc),
                    Err(e) => last_err = e,
                }
            }
            Err(last_err)
        }
    }

    unsafe fn open(
        activate: &IMFActivate,
        device: &ID3D11Device,
        w: u32,
        h: u32,
        fps: u32,
        bitrate: u32,
    ) -> Result<Self> {
        // SAFETY: (all below) calls on objects created here.
        unsafe {
            let mft: IMFTransform = activate.ActivateObject()?;
            let attrs = mft.GetAttributes()?;
            attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);

            let mut token = 0u32;
            let mut manager: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or_else(|| fail("no device manager"))?;
            manager.ResetDevice(device, token)?;
            mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;

            let codec: Option<ICodecAPI> = mft.cast().ok();
            if let Some(c) = &codec {
                let set = |api: &GUID, v: u32| {
                    let _ = c.SetValue(api, &VARIANT::from(v));
                };
                set(
                    &CODECAPI_AVEncCommonRateControlMode,
                    eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32,
                );
                set(&CODECAPI_AVEncCommonMeanBitRate, bitrate);
                set(
                    &CODECAPI_AVEncCommonMaxBitRate,
                    bitrate.saturating_mul(3) / 2,
                );
                // A key frame every two seconds: a clip starts at most 2 s early.
                set(&CODECAPI_AVEncMPVGOPSize, fps * 2);
                set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0);
                set(&CODECAPI_AVLowLatencyMode, 1);
                set(&CODECAPI_AVEncCommonQualityVsSpeed, 70);
            }

            let out = MFCreateMediaType()?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            set_size(&out, &MF_MT_FRAME_SIZE, w, h)?;
            set_size(&out, &MF_MT_FRAME_RATE, fps, 1)?;
            set_size(&out, &MF_MT_PIXEL_ASPECT_RATIO, 1, 1)?;
            out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            out.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            out.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            mft.SetOutputType(0, &out, 0)?;

            let inp = MFCreateMediaType()?;
            inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            inp.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            set_size(&inp, &MF_MT_FRAME_SIZE, w, h)?;
            set_size(&inp, &MF_MT_FRAME_RATE, fps, 1)?;
            set_size(&inp, &MF_MT_PIXEL_ASPECT_RATIO, 1, 1)?;
            inp.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            mft.SetInputType(0, &inp, 0)?;

            let info = mft.GetOutputStreamInfo(0)?;
            let provides = info.dwFlags
                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32
                    | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32)
                != 0;
            let events: IMFMediaEventGenerator = mft.cast()?;
            mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Self {
                mft,
                events,
                codec,
                provides,
                out_size: info.cbSize.max(w * h),
            })
        }
    }

    fn force_key(&self) {
        if let Some(c) = &self.codec {
            // SAFETY: a live codec interface.
            unsafe {
                let _ = c.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
            }
        }
    }

    fn input(&self, tex: &ID3D11Texture2D, time: i64, duration: i64) -> Result<()> {
        // SAFETY: a sample wrapping a texture of the encoder's device.
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false)?;
            if let Ok(b2) = buffer.cast::<IMF2DBuffer>() {
                let len = b2.GetContiguousLength()?;
                buffer.SetCurrentLength(len)?;
            }
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration)?;
            self.mft.ProcessInput(0, &sample, 0)
        }
    }

    fn output(&self) -> Result<Option<Packet>> {
        // SAFETY: ProcessOutput with one buffer; the sample is taken back.
        unsafe {
            let own = if self.provides {
                None
            } else {
                let s = MFCreateSample()?;
                let b = MFCreateMemoryBuffer(self.out_size)?;
                s.AddBuffer(&b)?;
                Some(s)
            };
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(own),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            let r = self.mft.ProcessOutput(0, &mut buffers, &mut status);
            let sample = ManuallyDrop::take(&mut buffers[0].pSample);
            ManuallyDrop::drop(&mut buffers[0].pEvents);
            if let Err(e) = r {
                if e.code() == MF_E_TRANSFORM_STREAM_CHANGE {
                    // The encoder settled its output type: take it again.
                    if let Ok(t) = self.mft.GetOutputAvailableType(0, 0) {
                        let _ = self.mft.SetOutputType(0, &t, 0);
                    }
                    return Ok(None);
                }
                if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT {
                    return Ok(None);
                }
                return Err(e);
            }
            let Some(sample) = sample else {
                return Ok(None);
            };
            let time = sample.GetSampleTime().unwrap_or(0);
            let key = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            buffer.Lock(&mut ptr, None, Some(&mut len))?;
            let data = std::slice::from_raw_parts(ptr, len as usize).to_vec();
            buffer.Unlock()?;
            Ok(Some(Packet { time, key, data }))
        }
    }
}

/// The size the video is encoded at: the screen's, scaled down to
/// `max_height` if taller, both even (NV12 needs it).
pub fn output_size(w: u32, h: u32, max_height: u32) -> (u32, u32) {
    let (w, h) = if max_height > 0 && h > max_height {
        let nw = (u64::from(w) * u64::from(max_height) / u64::from(h)) as u32;
        (nw, max_height)
    } else {
        (w, h)
    };
    (w & !1, h & !1)
}

/// The bitrate for a size, frame rate and quality (bits per pixel per frame).
pub fn bitrate(w: u32, h: u32, fps: u32, bpp: f64) -> u32 {
    let b = f64::from(w) * f64::from(h) * f64::from(fps) * bpp;
    b.clamp(2_000_000.0, 120_000_000.0) as u32
}

/// Runs the video side until `stop`: frames go to `sink`, requests are
/// served between frames. Returns the encoded size once started (through
/// `ready`).
pub fn run(
    opts: &VideoOptions,
    stop: &AtomicBool,
    requests: &Receiver<VideoRequest>,
    ready: impl FnOnce(u32, u32, u32),
    mut sink: impl FnMut(Packet),
) -> Result<()> {
    let mut screen = Screen::open(opts.monitor)?;
    let (w, h) = output_size(screen.width, screen.height, opts.max_height);
    let fps = opts.fps.clamp(15, 144);
    let rate = bitrate(w, h, fps, opts.bits_per_pixel);
    let mut conv = Converter::new(&screen, w, h, fps)?;
    let enc = Encoder::new(&screen.device, w, h, fps, rate)?;
    ready(w, h, rate);
    // A first picture, so the first frames are not black.
    let _ = screen.grab(100)?;

    let period = 10_000_000 / i64::from(fps);
    let mut next = qpc_100ns();
    while !stop.load(Ordering::Relaxed) {
        // SAFETY: a live event generator; blocks until the encoder asks.
        let event = unsafe {
            enc.events
                .GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))?
        };
        // SAFETY: a live event.
        let kind = unsafe { event.GetType()? };
        if kind == METransformNeedInput.0 as u32 {
            // Keep the latest picture fresh until this frame's time.
            loop {
                let wait = (next - qpc_100ns()) / 10_000;
                if wait <= 0 {
                    break;
                }
                screen.grab(wait as u32)?;
            }
            // Behind by more than a frame (a hitch): skip ahead, don't burst.
            let now = qpc_100ns();
            if now - next > period * 2 {
                next = now;
            }
            while let Ok(req) = requests.try_recv() {
                match req {
                    VideoRequest::Screenshot(reply) => {
                        if let Ok(px) = screen.pixels() {
                            let _ = reply.send((screen.width, screen.height, px));
                        }
                    }
                    VideoRequest::KeyFrame => enc.force_key(),
                }
            }
            screen.compose(opts.cursor);
            let tex = conv.convert()?;
            enc.input(&tex, next, period)?;
            next += period;
        } else if kind == METransformHaveOutput.0 as u32 {
            if let Some(p) = enc.output()? {
                sink(p);
            }
        } else if kind == METransformDrainComplete.0 as u32 {
            break;
        }
    }
    // SAFETY: ending the stream on a live encoder.
    unsafe {
        let _ = enc.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
        let _ = enc.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_even_and_scaled() {
        assert_eq!(output_size(2560, 1440, 0), (2560, 1440));
        assert_eq!(output_size(2560, 1440, 1080), (1920, 1080));
        assert_eq!(output_size(1365, 767, 0), (1364, 766));
    }

    #[test]
    fn bitrate_follows_size_and_is_bounded() {
        assert_eq!(bitrate(1920, 1080, 60, 0.1), 12_441_600);
        assert_eq!(bitrate(10, 10, 15, 0.1), 2_000_000);
    }
}
