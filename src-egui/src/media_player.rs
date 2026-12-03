//! Plays a saved clip inside the capture panel, with its sound: Windows'
//! own Media Engine decodes it on the graphics card; each new frame is
//! scaled down to the panel's size there and handed to the UI as pixels.
//!
//! One thread per open clip; closing the viewer (dropping the `Player`)
//! ends it.

#![allow(unsafe_code)]

use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

/// A frame ready for the UI: RGBA, its size, and a counter that moves on
/// every new one.
#[derive(Clone, Default)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub serial: u64,
}

/// Where the clip is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayState {
    pub duration: f64,
    pub position: f64,
    pub playing: bool,
    pub ended: bool,
    pub failed: bool,
}

pub enum Cmd {
    Play,
    Pause,
    Seek(f64),
    Volume(f64),
}

pub struct Player {
    tx: Sender<Option<Cmd>>,
    pub frame: Arc<Mutex<Frame>>,
    pub state: Arc<Mutex<PlayState>>,
}

impl Player {
    /// Opens `path` and starts playing; `max` is the largest frame size
    /// the UI wants (the frame keeps the clip's shape inside it).
    pub fn open(path: PathBuf, max: (u32, u32), ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let frame = Arc::new(Mutex::new(Frame::default()));
        let state = Arc::new(Mutex::new(PlayState::default()));
        let (f, s) = (Arc::clone(&frame), Arc::clone(&state));
        let _ = std::thread::Builder::new()
            .name("clip-player".into())
            .spawn(move || {
                #[cfg(windows)]
                if win::run(&path, max, &rx, &f, &s, &ctx).is_err() {
                    s.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .failed = true;
                    ctx.request_repaint();
                }
                #[cfg(not(windows))]
                let _ = (path, max, rx, f, s, ctx);
            });
        Self { tx, frame, state }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(Some(cmd));
    }

    pub fn state(&self) -> PlayState {
        *self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // `None` ends the thread.
        let _ = self.tx.send(None);
    }
}

#[cfg(windows)]
mod win {
    use super::{Cmd, Frame, PlayState};
    use std::sync::mpsc::Receiver;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use windows::core::{implement, Interface, BSTR};
    use windows::Win32::Foundation::{HMODULE, RECT};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Media::MediaFoundation::{
        CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFDXGIDeviceManager, IMFMediaEngine,
        IMFMediaEngineClassFactory, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl,
        MFCreateAttributes, MFCreateDXGIDeviceManager, MFShutdown, MFStartup, MFARGB,
        MFSTARTUP_FULL, MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER,
        MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_VERSION,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };

    #[implement(IMFMediaEngineNotify)]
    struct Notify;

    impl IMFMediaEngineNotify_Impl for Notify_Impl {
        fn EventNotify(&self, _: u32, _: usize, _: u32) -> windows::core::Result<()> {
            Ok(())
        }
    }

    struct Surfaces {
        size: (u32, u32),
        target: ID3D11Texture2D,
        staging: ID3D11Texture2D,
    }

    fn surfaces(device: &ID3D11Device, w: u32, h: u32) -> windows::core::Result<Surfaces> {
        let mut desc = D3D11_TEXTURE2D_DESC {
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
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let mut target = None;
        let mut staging = None;
        // SAFETY: plain texture creation on a live device.
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut target))?;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            device.CreateTexture2D(&desc, None, Some(&mut staging))?;
        }
        let missing = windows::core::Error::empty;
        Ok(Surfaces {
            size: (w, h),
            target: target.ok_or_else(missing)?,
            staging: staging.ok_or_else(missing)?,
        })
    }

    pub fn run(
        path: &std::path::Path,
        max: (u32, u32),
        rx: &Receiver<Option<Cmd>>,
        frame: &Arc<Mutex<Frame>>,
        state: &Arc<Mutex<PlayState>>,
        ui: &egui::Context,
    ) -> windows::core::Result<()> {
        // SAFETY: COM and Media Foundation for this thread, undone at the
        // end; every object is owned here.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let result = (|| -> windows::core::Result<()> {
                let mut device = None;
                let mut ctx = None;
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                    Some(&[D3D_FEATURE_LEVEL_11_0]),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                )?;
                let missing = windows::core::Error::empty;
                let device: ID3D11Device = device.ok_or_else(missing)?;
                let ctx: ID3D11DeviceContext = ctx.ok_or_else(missing)?;
                let _ = device
                    .cast::<ID3D11Multithread>()?
                    .SetMultithreadProtected(true);
                let mut token = 0u32;
                let mut manager: Option<IMFDXGIDeviceManager> = None;
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let manager = manager.ok_or_else(missing)?;
                manager.ResetDevice(&device, token)?;
                let notify: IMFMediaEngineNotify = Notify.into();
                let mut attrs: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attrs, 3)?;
                let attrs = attrs.ok_or_else(missing)?;
                attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
                attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
                attrs.SetUINT32(
                    &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                    DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
                )?;
                let factory: IMFMediaEngineClassFactory =
                    CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
                let engine: IMFMediaEngine = factory.CreateInstance(0, &attrs)?;
                engine.SetSource(&BSTR::from(path.as_os_str().to_string_lossy().as_ref()))?;
                engine.Play()?;

                let mut surf: Option<Surfaces> = None;
                let mut serial = 0u64;
                let mut last_pts = -1i64;
                loop {
                    // Commands; `None` (or a closed channel) ends it.
                    loop {
                        match rx.try_recv() {
                            Ok(Some(cmd)) => match cmd {
                                Cmd::Play => {
                                    if engine.IsEnded().as_bool() {
                                        let _ = engine.SetCurrentTime(0.0);
                                    }
                                    let _ = engine.Play();
                                }
                                Cmd::Pause => {
                                    let _ = engine.Pause();
                                }
                                Cmd::Seek(t) => {
                                    let _ = engine.SetCurrentTime(t);
                                }
                                Cmd::Volume(v) => {
                                    let _ = engine.SetVolume(v.clamp(0.0, 1.0));
                                }
                            },
                            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                let _ = engine.Shutdown();
                                return Ok(());
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        }
                    }
                    let now = PlayState {
                        duration: engine.GetDuration(),
                        position: engine.GetCurrentTime(),
                        playing: !engine.IsPaused().as_bool() && !engine.IsEnded().as_bool(),
                        ended: engine.IsEnded().as_bool(),
                        failed: false,
                    };
                    let changed = {
                        let mut s = state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let c = (s.position - now.position).abs() > 0.05
                            || s.playing != now.playing
                            || (s.duration - now.duration).abs() > 0.01;
                        *s = now;
                        c
                    };
                    let tick = engine.OnVideoStreamTick().ok();
                    if let Some(pts) = tick.filter(|p| *p != last_pts) {
                        last_pts = pts;
                        let (mut vw, mut vh) = (0u32, 0u32);
                        let _ = engine.GetNativeVideoSize(Some(&mut vw), Some(&mut vh));
                        if vw > 0 && vh > 0 {
                            let k = (max.0 as f32 / vw as f32)
                                .min(max.1 as f32 / vh as f32)
                                .min(1.0);
                            let (w, h) = (
                                ((vw as f32 * k) as u32).max(2) & !1,
                                ((vh as f32 * k) as u32).max(2) & !1,
                            );
                            if surf.as_ref().is_none_or(|s| s.size != (w, h)) {
                                surf = Some(surfaces(&device, w, h)?);
                            }
                            if let Some(s) = &surf {
                                let dst = RECT {
                                    left: 0,
                                    top: 0,
                                    right: w as i32,
                                    bottom: h as i32,
                                };
                                let black = MFARGB {
                                    rgbBlue: 0,
                                    rgbGreen: 0,
                                    rgbRed: 0,
                                    rgbAlpha: 255,
                                };
                                if engine
                                    .TransferVideoFrame(&s.target, None, &dst, Some(&black))
                                    .is_ok()
                                {
                                    ctx.CopyResource(&s.staging, &s.target);
                                    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                                    if ctx
                                        .Map(&s.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                                        .is_ok()
                                    {
                                        let mut rgba = vec![0u8; (w * h * 4) as usize];
                                        for y in 0..h as usize {
                                            let row = std::slice::from_raw_parts(
                                                map.pData
                                                    .cast::<u8>()
                                                    .add(y * map.RowPitch as usize),
                                                w as usize * 4,
                                            );
                                            let out = &mut rgba
                                                [y * w as usize * 4..(y + 1) * w as usize * 4];
                                            for (o, i) in out
                                                .as_chunks_mut::<4>()
                                                .0
                                                .iter_mut()
                                                .zip(row.as_chunks::<4>().0)
                                            {
                                                *o = [i[2], i[1], i[0], 255];
                                            }
                                        }
                                        ctx.Unmap(&s.staging, 0);
                                        serial += 1;
                                        *frame
                                            .lock()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                            Frame {
                                                width: w,
                                                height: h,
                                                rgba,
                                                serial,
                                            };
                                        ui.request_repaint();
                                    }
                                }
                            }
                        }
                    } else if changed {
                        ui.request_repaint();
                    }
                    std::thread::sleep(Duration::from_millis(8));
                }
            })();
            let _ = MFShutdown();
            CoUninitialize();
            result
        }
    }
}

/// How long a clip runs, in seconds, from its MP4 header (`mvhd`); `None`
/// when it can't be read (still being written, another format).
pub fn mp4_duration(path: &std::path::Path) -> Option<f64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut at = 0u64;
    // Top-level boxes until `moov`.
    let moov_end = loop {
        if at + 8 > len {
            return None;
        }
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = u64::from(u32::from_be_bytes(h[0..4].try_into().ok()?));
        let kind: [u8; 4] = h[4..8].try_into().ok()?;
        let mut head = 8;
        if size == 1 {
            f.read_exact(&mut h[8..16]).ok()?;
            size = u64::from_be_bytes(h[8..16].try_into().ok()?);
            head = 16;
        } else if size == 0 {
            size = len - at;
        }
        if size < head {
            return None;
        }
        if &kind == b"moov" {
            break (at + head, at + size);
        }
        at += size;
    };
    // Inside `moov`, the `mvhd` box.
    let (mut at, end) = moov_end;
    while at + 8 <= end {
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0u8; 8];
        f.read_exact(&mut h).ok()?;
        let size = u64::from(u32::from_be_bytes(h[0..4].try_into().ok()?));
        if &h[4..8] == b"mvhd" {
            let mut v = [0u8; 4];
            f.read_exact(&mut v).ok()?;
            let (scale, dur) = if v[0] == 1 {
                let mut b = [0u8; 28];
                f.read_exact(&mut b).ok()?;
                (
                    u32::from_be_bytes(b[16..20].try_into().ok()?),
                    u64::from_be_bytes(b[20..28].try_into().ok()?),
                )
            } else {
                let mut b = [0u8; 16];
                f.read_exact(&mut b).ok()?;
                (
                    u32::from_be_bytes(b[8..12].try_into().ok()?),
                    u64::from(u32::from_be_bytes(b[12..16].try_into().ok()?)),
                )
            };
            return (scale > 0 && dur > 0).then(|| dur as f64 / f64::from(scale));
        }
        if size < 8 {
            return None;
        }
        at += size;
    }
    None
}

/// `m:ss` (or `h:mm:ss`) for a length in seconds.
pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_reads_like_a_player() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(65.4), "1:05");
        assert_eq!(clock(3725.0), "1:02:05");
    }

    #[test]
    fn the_length_comes_from_the_movie_header() {
        let dir = std::env::temp_dir().join(format!("vanta-mp4-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.mp4");
        // ftyp, then moov with an mvhd (version 0): timescale 1000, 12.5 s.
        let mut b = Vec::new();
        b.extend_from_slice(&16u32.to_be_bytes());
        b.extend_from_slice(b"ftypisom\0\0\0\0");
        let mut mvhd = Vec::new();
        mvhd.extend_from_slice(&[0, 0, 0, 0]);
        mvhd.extend_from_slice(&[0; 8]);
        mvhd.extend_from_slice(&1000u32.to_be_bytes());
        mvhd.extend_from_slice(&12500u32.to_be_bytes());
        let mvhd_box = [&((mvhd.len() + 8) as u32).to_be_bytes()[..], b"mvhd", &mvhd].concat();
        let moov = [
            &((mvhd_box.len() + 8) as u32).to_be_bytes()[..],
            b"moov",
            &mvhd_box,
        ]
        .concat();
        b.extend_from_slice(&moov);
        std::fs::write(&file, b).unwrap();
        assert_eq!(mp4_duration(&file), Some(12.5));
        let _ = std::fs::remove_dir_all(dir);
    }
}
