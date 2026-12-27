//! `vanta-video` — plays a video as the desktop background (`07` P3.1).
//!
//! Started and watched by VANTA while the Desktop page's video shows
//! (`video_supervisor`). One borderless window per screen is put into the
//! desktop's `WorkerW`, behind the icons. Windows' Media Engine decodes the
//! video on the GPU into frames of its own, which go to a swap chain for
//! composition: a DirectComposition visual in each window shows it, and
//! the visual's effects are the page's dim, blur and tint (the same sums
//! as a picture's copy, `desktop_copy::adjusted`). A video background
//! costs about as much as watching the same video in a player. It decodes
//! once, however many screens show it; across all screens, each shows its
//! part of the one picture.
//!
//! The video pauses on its own while a full-screen program is in front,
//! while maximised windows cover every screen it plays on, or on battery
//! (each can be turned off), and when VANTA says so on its input ("pause",
//! "play"; `video_pause`: the PC busy, a game, Remote Desktop, the screens
//! off). Paused, it keeps its frame and decodes and draws nothing. Every
//! option applies within a second of being saved: the settings file is read
//! again when it changes. A window shows from the video's first frame on;
//! until then Windows' picture stays.
//!
//! How it is drawn (`07` P3.5): at most the frames a second chosen (never
//! more than 100), each screen's frames at most the lines chosen when the
//! file has more (DirectComposition scales them to the screen), decoded on
//! the power-saving graphics card when chosen and the PC has one apart
//! from its high-performance card, and an HDR video in HDR when chosen and
//! every screen it plays on is in HDR mode: frames of 16-bit floats in
//! scRGB, the colour space Microsoft's Advanced Color guide gives apps.
//! Otherwise the Media Engine maps it to 8-bit SDR frames. A screen turned
//! to HDR or back ends the player, and VANTA starts it again in the new
//! mode. `VANTA_VIDEO_HDR=1` takes every screen as in HDR mode (the lab's
//! machines have no HDR screen).
//!
//! The process exits when VANTA is gone, when the video can't be played
//! (VANTA then stops restarting it), or when the video is turned off.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use vanta_core::desktop_background::Fit;

/// Where the video goes on a screen: the part of the video shown
/// (`[left, top, right, bottom]`, 0–1) and the rectangle of the screen it
/// covers (px, from the screen's corner).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placement {
    src: [f32; 4],
    dst: [i32; 4],
}

/// The [`Placement`] of a `video`-sized video on the screen at `screen`
/// (desktop px) for a fit; Span lays it over the whole desktop, `all`.
fn place(fit: Fit, video: (u32, u32), screen: [i32; 4], all: [i32; 4]) -> Placement {
    let (vw, vh) = (video.0.max(1) as f32, video.1.max(1) as f32);
    let (sw, sh) = (
        (screen[2] - screen[0]).max(1) as f32,
        (screen[3] - screen[1]).max(1) as f32,
    );
    let whole = [0, 0, sw as i32, sh as i32];
    let centre = |fx: f32, fy: f32| {
        [
            (1.0 - fx) / 2.0,
            (1.0 - fy) / 2.0,
            (1.0 + fx) / 2.0,
            (1.0 + fy) / 2.0,
        ]
    };
    let centred = |w: f32, h: f32, src: [f32; 4]| {
        let x = ((sw - w) / 2.0).round() as i32;
        let y = ((sh - h) / 2.0).round() as i32;
        Placement {
            src,
            dst: [x, y, x + w.round() as i32, y + h.round() as i32],
        }
    };
    match fit {
        Fit::Stretch => Placement {
            src: [0.0, 0.0, 1.0, 1.0],
            dst: whole,
        },
        Fit::Fit => {
            let k = (sw / vw).min(sh / vh);
            centred(vw * k, vh * k, [0.0, 0.0, 1.0, 1.0])
        }
        Fit::Center => {
            // Its own size, cropped where it is larger than the screen.
            let (w, h) = (vw.min(sw), vh.min(sh));
            centred(w, h, centre(w / vw, h / vh))
        }
        Fit::Span => {
            // Filling the whole desktop; this screen shows its part.
            let (aw, ah) = (
                (all[2] - all[0]).max(1) as f32,
                (all[3] - all[1]).max(1) as f32,
            );
            let k = (aw / vw).max(ah / vh);
            let (w, h) = (vw * k, vh * k);
            let left = all[0] as f32 + (aw - w) / 2.0;
            let top = all[1] as f32 + (ah - h) / 2.0;
            let part = |at: i32, from: f32, size: f32| ((at as f32 - from) / size).clamp(0.0, 1.0);
            Placement {
                src: [
                    part(screen[0], left, w),
                    part(screen[1], top, h),
                    part(screen[2], left, w),
                    part(screen[3], top, h),
                ],
                dst: whole,
            }
        }
        // Fill: covers the screen, cropping the sides that stick out.
        _ => {
            let k = (sw / vw).max(sh / vh);
            Placement {
                src: centre((sw / (vw * k)).min(1.0), (sh / (vh * k)).min(1.0)),
                dst: whole,
            }
        }
    }
}

/// A screen's frames' size, `lines` the most lines (the shorter side) they
/// are drawn with: the screen's own size when it is not above it.
fn drawn_size(screen: (u32, u32), lines: Option<u32>) -> (u32, u32) {
    let short = screen.0.min(screen.1).max(1);
    match lines {
        Some(lines) if lines < short => {
            let k = f64::from(lines) / f64::from(short);
            (
                ((f64::from(screen.0) * k).round() as u32).max(1),
                ((f64::from(screen.1) * k).round() as u32).max(1),
            )
        }
        _ => screen,
    }
}

/// Which of the video's frames are drawn under a cap: a frame is drawn
/// once its time reaches the next one due, so the frames drawn stay even
/// (a 60 a second video capped at 50 draws 50, not 30).
#[derive(Debug, Default)]
struct Pace {
    /// When the next frame is due, seconds of the video.
    due: Option<f64>,
}

impl Pace {
    /// Whether the frame at `t` seconds is drawn, `most` a second at most.
    fn take(&mut self, t: f64, most: u32) -> bool {
        let step = 1.0 / f64::from(most.max(1));
        match self.due {
            // Within a step of the one due: drawn once it is reached (half
            // a millisecond early still counts: rounded timestamps).
            Some(due) if t >= due - step && t <= due + step => {
                let draw = t + 0.0005 >= due;
                if draw {
                    self.due = Some(due + step);
                }
                draw
            }
            // The first, or the video looped, jumped or is slower than
            // the cap: drawn, and the count starts again from it.
            _ => {
                self.due = Some(t + step);
                true
            }
        }
    }
}

/// The colour matrix of the dim and tint (`desktop_copy::adjusted`: each
/// channel moved toward the tint by its amount, then darkened), rows in
/// Direct2D's order: red, green, blue, alpha in, then the offsets.
fn colour_matrix(adjust: &vanta_core::desktop::Adjust) -> [f32; 20] {
    let keep = 1.0 - adjust.dim;
    let (tint, amount) = adjust.tint.map_or(([0.0; 3], 0.0), |(c, a)| {
        (c.map(|v| f32::from(v) / 255.0), a)
    });
    let k = (1.0 - amount) * keep;
    let off = |c: f32| c * amount * keep;
    [
        k,
        0.0,
        0.0,
        0.0,
        0.0,
        k,
        0.0,
        0.0,
        0.0,
        0.0,
        k,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        off(tint[0]),
        off(tint[1]),
        off(tint[2]),
        0.0,
    ]
}

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    win::run();
}

#[cfg(windows)]
mod win {
    use super::{colour_matrix, drawn_size, place, Pace};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime};

    use vanta::{game_window, win32_wallpaper};
    use vanta_core::desktop::{Adjust, Facts, Quality};
    use vanta_core::desktop_background::Fit;
    use vanta_core::{debug, settings};
    use windows::core::{implement, w, Interface, BSTR, PCWSTR};
    use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_BORDER_MODE_HARD, D2D_MATRIX_5X4_F, D2D_MATRIX_5X4_F_0,
    };
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_0,
        D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
        ID3D11RenderTargetView, ID3D11Texture2D, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    };
    use windows::Win32::Graphics::DirectComposition::{
        DCompositionCreateDevice3, IDCompositionColorMatrixEffect, IDCompositionDesktopDevice,
        IDCompositionDevice3, IDCompositionEffect, IDCompositionGaussianBlurEffect,
        IDCompositionTarget, IDCompositionVisual, IDCompositionVisual2, IDCompositionVisual3,
        DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_ALPHA_MODE_IGNORE, DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_FORMAT,
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIFactory1, IDXGIFactory2, IDXGIOutput,
        IDXGISwapChain1, IDXGISwapChain3, DXGI_PRESENT, DXGI_SCALING_STRETCH,
        DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    };
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows::Win32::Media::MediaFoundation::{
        CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFDXGIDeviceManager, IMFMediaEngine,
        IMFMediaEngineClassFactory, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl,
        MFCreateAttributes, MFCreateDXGIDeviceManager, MFStartup, MFVideoNormalizedRect, MFARGB,
        MFSTARTUP_FULL, MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER,
        MF_MEDIA_ENGINE_EVENT_ERROR, MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_VERSION,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IsWindow, PeekMessageW,
        RegisterClassW, SetWindowPos, ShowWindow, TranslateMessage, HWND_BOTTOM, MSG, PM_REMOVE,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_NOACTIVATE,
        WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_POPUP,
    };
    use windows_numerics::Matrix3x2;

    const CLASS: PCWSTR = w!("VantaVideo");

    /// The width the blur's pixels are counted at (`desktop::MOST_BLUR`).
    const BLUR_WIDTH: f32 = 1920.0;

    /// Whether VANTA last said "pause" on the input.
    static TOLD: AtomicBool = AtomicBool::new(false);

    /// Follows VANTA's word on the input, until it ends.
    fn listen() {
        let _ = std::thread::Builder::new().name("told".into()).spawn(|| {
            use std::io::BufRead;
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                match line.trim() {
                    "pause" => TOLD.store(true, Ordering::Relaxed),
                    "play" => TOLD.store(false, Ordering::Relaxed),
                    _ => {}
                }
            }
        });
    }

    fn app_data_dir() -> PathBuf {
        vanta_core::paths::data_dir().unwrap_or_else(|| PathBuf::from("."))
    }

    /// The frames' format: 16-bit floats for HDR, else 8-bit.
    fn format(hdr: bool) -> DXGI_FORMAT {
        if hdr {
            DXGI_FORMAT_R16G16B16A16_FLOAT
        } else {
            DXGI_FORMAT_B8G8R8A8_UNORM
        }
    }

    fn log(dir: &Path, message: &str) {
        debug::append_debug_log(dir, &format!("vanta-video: {message}"));
    }

    fn fail() -> windows::core::Error {
        windows::core::Error::from_hresult(windows::core::HRESULT(-1))
    }

    /// What the player takes from the settings.
    #[derive(Clone, PartialEq)]
    struct Options {
        enabled: bool,
        path: String,
        fit: Fit,
        /// Plays on this screen only (Windows' monitor id).
        monitor: Option<String>,
        muted: bool,
        volume: f64,
        /// The most frames drawn a second (1–100).
        fps_cap: u32,
        quality: Quality,
        pause_fullscreen: bool,
        pause_covered: bool,
        pause_battery: bool,
        adjust: Adjust,
    }

    /// A value given on the command line (`--path`, `--monitor`).
    fn arg(name: &str) -> Option<String> {
        let mut args = std::env::args();
        while let Some(a) = args.next() {
            if a == name {
                return args.next();
            }
        }
        None
    }

    impl Options {
        fn from(s: &settings::Settings) -> Self {
            // Started for one of the Desktop page's videos (`--path`, and
            // `--monitor` with each screen its own); without them, the
            // first it chose.
            let given = arg("--path");
            let own = vanta_core::desktop::players(s, &[])
                .into_iter()
                .next()
                .map(|(_, p)| p);
            let pause = vanta_core::desktop::pause(s);
            let (fit, adjust) = vanta_core::desktop::player_look(s);
            Self {
                enabled: given.is_some() || own.is_some(),
                path: given.or(own).unwrap_or_default(),
                fit,
                monitor: arg("--monitor"),
                muted: s.video_wallpaper_muted,
                volume: s.video_wallpaper_volume.clamp(0.0, 1.0),
                fps_cap: vanta_core::desktop::fps_cap(s.video_wallpaper_fps_cap),
                quality: s.desktop.quality,
                pause_fullscreen: pause.full_screen,
                pause_covered: pause.covered,
                pause_battery: pause.battery,
                adjust,
            }
        }
    }

    /// The Media Engine's events: only an error matters here.
    #[implement(IMFMediaEngineNotify)]
    struct Notify {
        error: Arc<AtomicBool>,
        last: Arc<AtomicU32>,
    }

    impl IMFMediaEngineNotify_Impl for Notify_Impl {
        fn EventNotify(
            &self,
            event: u32,
            _param1: usize,
            param2: u32,
        ) -> windows::core::Result<()> {
            if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
                self.last.store(param2, Ordering::Relaxed);
                self.error.store(true, Ordering::Relaxed);
            }
            Ok(())
        }
    }

    /// One screen's window and what shows in it.
    struct Target {
        hwnd: HWND,
        monitor: HMONITOR,
        /// The screen, desktop px.
        rect: [i32; 4],
        swap: IDXGISwapChain1,
        rtv: ID3D11RenderTargetView,
        /// The frames' size, px: the screen's, or smaller under a
        /// resolution cap.
        size: (u32, u32),
        /// Holds the effects; the frames are in a visual inside it, scaled
        /// to the screen, so the blur keeps the screen's pixels.
        visual: IDCompositionVisual3,
        _frames: IDCompositionVisual2,
        /// Frames in scRGB: the colour matrix may go past white.
        hdr: bool,
        matrix: IDCompositionColorMatrixEffect,
        blur: IDCompositionGaussianBlurEffect,
        _target: IDCompositionTarget,
        /// Shown once a frame is in it.
        shown: bool,
    }

    impl Drop for Target {
        fn drop(&mut self) {
            // SAFETY: our own window, destroyed once.
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }

    impl Target {
        /// The dim, blur and tint as `adjust` has them (none: no effect).
        fn adjust(&self, adjust: &Adjust) -> windows::core::Result<()> {
            // SAFETY: plain calls on this target's own composition objects.
            unsafe {
                if adjust.none() {
                    return self.visual.SetEffect(None::<&IDCompositionEffect>);
                }
                let m = D2D_MATRIX_5X4_F {
                    Anonymous: D2D_MATRIX_5X4_F_0 {
                        m: colour_matrix(adjust),
                    },
                };
                self.matrix.SetMatrix(&m)?;
                self.matrix.SetClampOutput(!self.hdr)?;
                if adjust.blur > 0.0 {
                    let width = (self.rect[2] - self.rect[0]).max(1) as f32;
                    self.blur
                        .SetStandardDeviation2(adjust.blur * width / BLUR_WIDTH)?;
                    self.blur.SetBorderMode(D2D1_BORDER_MODE_HARD)?;
                    self.blur.SetInput(0, &self.matrix, 0)?;
                    self.visual.SetEffect(&self.blur)
                } else {
                    self.visual.SetEffect(&self.matrix)
                }
            }
        }
    }

    struct Player {
        dir: PathBuf,
        device: ID3D11Device,
        ctx: ID3D11DeviceContext,
        factory: IDXGIFactory2,
        dcomp: IDCompositionDesktopDevice,
        effects: IDCompositionDevice3,
        engine: IMFMediaEngine,
        error: Arc<AtomicBool>,
        error_code: Arc<AtomicU32>,
        opts: Options,
        targets: Vec<Target>,
        /// The whole desktop, px (Span lays the video over it).
        all: [i32; 4],
        video: (u32, u32),
        /// The file, as its reader says it (size, rate, HDR).
        facts: Option<Facts>,
        /// Frames in 16-bit floats in scRGB (HDR in HDR).
        hdr: bool,
        /// Tells when a screen changes (to or from HDR mode).
        screens: Option<IDXGIFactory1>,
        /// A screen went to or from HDR mode: the player ends and is
        /// started again.
        afresh: bool,
        last_pts: i64,
        pace: Pace,
        /// Frames drawn since `counting`: 5 s after the start or a new
        /// cap, the count goes to the log.
        drawn: u32,
        counting: Option<Instant>,
        /// The video's frame interval, from its timestamps (s).
        frame_s: f64,
        paused: bool,
        settings_mtime: Option<SystemTime>,
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // WM_ERASEBKGND: the visual paints the window.
        if msg == 0x0014 {
            return LRESULT(1);
        }
        // SAFETY: forwarding the message as received.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// The screens, main first: (monitor, screen rectangle).
    fn monitors() -> Vec<(HMONITOR, RECT, bool)> {
        unsafe extern "system" fn each(
            m: HMONITOR,
            _: HDC,
            _: *mut RECT,
            data: LPARAM,
        ) -> windows::core::BOOL {
            // SAFETY: `data` is the Vec passed below, alive for the call.
            let list = unsafe { &mut *(data.0 as *mut Vec<(HMONITOR, RECT, bool)>) };
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: `info` is sized as declared.
            if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
                list.push((m, info.rcMonitor, info.dwFlags & 1 != 0));
            }
            true.into()
        }
        let mut list: Vec<(HMONITOR, RECT, bool)> = Vec::new();
        // SAFETY: the callback only touches `list`, which outlives the call.
        unsafe {
            let _ =
                EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut list as *mut _ as isize));
        }
        list.sort_by_key(|(_, r, main)| (!*main, r.left, r.top));
        list
    }

    /// The one screen a player for `opts` is for, as Windows places it.
    fn only_rect(opts: &Options) -> Option<[i32; 4]> {
        let id = opts.monitor.as_ref()?;
        vanta_core::desktop_background::screens()
            .into_iter()
            .find(|s| &s.id == id)
            .map(|s| s.rect)
    }

    /// Whether a screen gets a window: the one screen it is for, or
    /// every screen.
    fn wants(opts: &Options, only: &Option<[i32; 4]>, r: &RECT) -> bool {
        match (&opts.monitor, only) {
            (Some(_), Some(o)) => *o == [r.left, r.top, r.right, r.bottom],
            (Some(_), None) => false,
            (None, _) => true,
        }
    }

    /// Whether the frames are HDR: an HDR video, chosen so, and every
    /// screen it plays on in HDR mode (one that is not would cut its
    /// highlights off).
    fn wants_hdr(opts: &Options, facts: Option<Facts>) -> bool {
        if !opts.quality.hdr || !facts.is_some_and(|f| f.hdr) {
            return false;
        }
        let only = only_rect(opts);
        let mine: Vec<HMONITOR> = monitors()
            .into_iter()
            .filter(|(_, r, _)| wants(opts, &only, r))
            .map(|(m, _, _)| m)
            .collect();
        if std::env::var_os("VANTA_VIDEO_HDR").is_some_and(|v| v == "1") {
            return !mine.is_empty();
        }
        let hdr = vanta::video_facts::screens_in_hdr();
        !mine.is_empty() && mine.iter().all(|m| hdr.contains(&(m.0 as isize)))
    }

    fn on_battery() -> bool {
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: `status` is a valid out-pointer.
        unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.ACLineStatus == 0
    }

    impl Player {
        fn new(dir: PathBuf, opts: Options) -> windows::core::Result<Self> {
            // SAFETY: start-up calls with valid arguments; every object
            // created is owned by the player.
            unsafe {
                let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                MFStartup(MF_VERSION, MFSTARTUP_FULL)?;

                let facts = vanta::video_facts::read(Path::new(&opts.path));
                let hdr = wants_hdr(&opts, facts);
                // The power-saving card decodes when chosen and the PC has
                // one apart from its high-performance card.
                let card = opts
                    .quality
                    .integrated
                    .then(vanta::video_facts::power_saving)
                    .flatten();
                let adapter: Option<IDXGIAdapter> = card.as_ref().and_then(|(a, _)| a.cast().ok());
                if let Some((_, name)) = &card {
                    debug::log_debug(&dir, &format!("vanta-video: decoding on {name}"));
                }
                if hdr {
                    debug::log_debug(&dir, "vanta-video: frames in HDR");
                }
                let mut device = None;
                let mut ctx = None;
                D3D11CreateDevice(
                    adapter.as_ref(),
                    if adapter.is_some() {
                        D3D_DRIVER_TYPE_UNKNOWN
                    } else {
                        D3D_DRIVER_TYPE_HARDWARE
                    },
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                    Some(&[
                        D3D_FEATURE_LEVEL_11_1,
                        D3D_FEATURE_LEVEL_11_0,
                        D3D_FEATURE_LEVEL_10_1,
                        D3D_FEATURE_LEVEL_10_0,
                    ]),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                )?;
                let device: ID3D11Device = device.ok_or_else(fail)?;
                let ctx: ID3D11DeviceContext = ctx.ok_or_else(fail)?;
                // The Media Engine uses the device from its own threads.
                let _ = device
                    .cast::<ID3D11Multithread>()?
                    .SetMultithreadProtected(true);

                let mut token = 0u32;
                let mut manager: Option<IMFDXGIDeviceManager> = None;
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let manager = manager.ok_or_else(fail)?;
                manager.ResetDevice(&device, token)?;

                let error = Arc::new(AtomicBool::new(false));
                let error_code = Arc::new(AtomicU32::new(0));
                let notify: IMFMediaEngineNotify = Notify {
                    error: Arc::clone(&error),
                    last: Arc::clone(&error_code),
                }
                .into();
                let mut attrs: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attrs, 3)?;
                let attrs = attrs.ok_or_else(fail)?;
                attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
                attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
                attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, format(hdr).0 as u32)?;
                let factory: IMFMediaEngineClassFactory =
                    CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
                let engine = factory.CreateInstance(0, &attrs)?;

                let hinstance = GetModuleHandleW(None)?;
                let class = WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: hinstance.into(),
                    lpszClassName: CLASS,
                    ..Default::default()
                };
                RegisterClassW(&class);

                let dcomp: IDCompositionDesktopDevice =
                    DCompositionCreateDevice3(&device.cast::<IDXGIDevice>()?)?;
                let effects: IDCompositionDevice3 = dcomp.cast()?;
                // Swap chains come from the factory of the device's own card.
                let dxgi: IDXGIFactory2 =
                    device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
                let mut player = Self {
                    dir,
                    device,
                    ctx,
                    factory: dxgi,
                    dcomp,
                    effects,
                    engine,
                    error,
                    error_code,
                    opts: opts.clone(),
                    targets: Vec::new(),
                    all: [0, 0, 0, 0],
                    video: (0, 0),
                    facts,
                    hdr,
                    screens: CreateDXGIFactory1().ok(),
                    afresh: false,
                    last_pts: -1,
                    pace: Pace::default(),
                    drawn: 0,
                    counting: Some(Instant::now()),
                    frame_s: 1.0 / 30.0,
                    paused: false,
                    settings_mtime: None,
                };
                player.load(&opts)?;
                player.build_targets();
                Ok(player)
            }
        }

        /// Opens the video and applies the playback options.
        fn load(&mut self, opts: &Options) -> windows::core::Result<()> {
            // SAFETY: plain calls on the live engine.
            unsafe {
                self.engine.SetLoop(true)?;
                self.apply_sound(opts)?;
                self.engine.SetSource(&BSTR::from(opts.path.as_str()))?;
                self.engine.Play()?;
            }
            self.video = (0, 0);
            self.last_pts = -1;
            self.paused = false;
            Ok(())
        }

        /// The sound. The video plays at its own speed: 0.1.0's speed has
        /// no row on the Desktop page, so it is not read.
        fn apply_sound(&self, opts: &Options) -> windows::core::Result<()> {
            // SAFETY: plain calls on the live engine.
            unsafe {
                self.engine.SetMuted(opts.muted)?;
                self.engine.SetVolume(opts.volume)?;
            }
            Ok(())
        }

        /// A window per screen that plays the video, put behind the icons.
        fn build_targets(&mut self) {
            self.targets.clear();
            let screens = monitors();
            debug::log_debug(
                &self.dir,
                &format!(
                    "vanta-video: {} screen(s): {}",
                    screens.len(),
                    screens
                        .iter()
                        .map(|(_, r, main)| format!(
                            "{}x{} at {},{}{}",
                            r.right - r.left,
                            r.bottom - r.top,
                            r.left,
                            r.top,
                            if *main { " (main)" } else { "" }
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
            self.all = screens
                .iter()
                .map(|(_, r, _)| [r.left, r.top, r.right, r.bottom])
                .reduce(|a, b| {
                    [
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        a[2].max(b[2]),
                        a[3].max(b[3]),
                    ]
                })
                .unwrap_or_default();
            let only = only_rect(&self.opts);
            for (monitor, r, _) in screens {
                if !wants(&self.opts, &only, &r) {
                    continue;
                }
                match self.target(monitor, r) {
                    Ok(t) => self.targets.push(t),
                    Err(e) => log(&self.dir, &format!("no window for a screen ({e})")),
                }
            }
            // SAFETY: plain call on the live device.
            if let Err(e) = unsafe { self.dcomp.Commit() } {
                log(&self.dir, &format!("the windows were not shown ({e})"));
            }
            // Draw the current frame into the new windows at once.
            self.last_pts = -1;
        }

        fn target(&self, monitor: HMONITOR, r: RECT) -> windows::core::Result<Target> {
            let screen = (
                (r.right - r.left).max(1) as u32,
                (r.bottom - r.top).max(1) as u32,
            );
            let lines = self
                .facts
                .and_then(|f| self.opts.quality.lines_for(f.short()));
            let (w, h) = drawn_size(screen, lines);
            debug::log_debug(
                &self.dir,
                &format!(
                    "vanta-video: frames {w}x{h} on a {}x{} screen",
                    screen.0, screen.1
                ),
            );
            // SAFETY: the class is registered; every handle created is owned
            // by the returned target.
            unsafe {
                let hinstance = GetModuleHandleW(None)?;
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
                    CLASS,
                    w!("VANTA Video"),
                    WS_POPUP,
                    r.left,
                    r.top,
                    screen.0 as i32,
                    screen.1 as i32,
                    None,
                    None,
                    Some(hinstance.into()),
                    None,
                )?;
                if win32_wallpaper::attach(hwnd.0 as isize) {
                    debug::log_debug(&self.dir, "vanta-video: put behind the desktop icons");
                } else {
                    log(
                        &self.dir,
                        "the desktop layer isn't there yet; trying again shortly",
                    );
                }
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_BOTTOM),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                let made = (|| {
                    let desc = DXGI_SWAP_CHAIN_DESC1 {
                        Width: w,
                        Height: h,
                        Format: format(self.hdr),
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                        BufferCount: 2,
                        Scaling: DXGI_SCALING_STRETCH,
                        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                        ..Default::default()
                    };
                    let swap = self.factory.CreateSwapChainForComposition(
                        &self.device,
                        &desc,
                        None::<&IDXGIOutput>,
                    )?;
                    let buffer: ID3D11Texture2D = swap.GetBuffer(0)?;
                    let mut rtv = None;
                    self.device
                        .CreateRenderTargetView(&buffer, None, Some(&mut rtv))?;
                    let rtv = rtv.ok_or_else(fail)?;
                    if self.hdr {
                        swap.cast::<IDXGISwapChain3>()?
                            .SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709)?;
                    }
                    let target = self.dcomp.CreateTargetForHwnd(hwnd, true)?;
                    let visual: IDCompositionVisual2 = self.dcomp.CreateVisual()?;
                    let frames: IDCompositionVisual2 = self.dcomp.CreateVisual()?;
                    frames.SetContent(&swap)?;
                    if (w, h) != screen {
                        frames.SetTransform2(&Matrix3x2::scale(
                            screen.0 as f32 / w as f32,
                            screen.1 as f32 / h as f32,
                        ))?;
                        frames.SetBitmapInterpolationMode(
                            DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR,
                        )?;
                    }
                    visual.AddVisual(&frames, true, None::<&IDCompositionVisual>)?;
                    target.SetRoot(&visual)?;
                    let matrix = self.effects.CreateColorMatrixEffect()?;
                    let blur = self.effects.CreateGaussianBlurEffect()?;
                    Ok::<_, windows::core::Error>((
                        swap,
                        rtv,
                        target,
                        visual.cast::<IDCompositionVisual3>()?,
                        frames,
                        matrix,
                        blur,
                    ))
                })();
                let (swap, rtv, target, visual, frames, matrix, blur) = match made {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = DestroyWindow(hwnd);
                        return Err(e);
                    }
                };
                let t = Target {
                    hwnd,
                    monitor,
                    rect: [r.left, r.top, r.right, r.bottom],
                    swap,
                    rtv,
                    size: (w, h),
                    visual,
                    _frames: frames,
                    hdr: self.hdr,
                    matrix,
                    blur,
                    _target: target,
                    shown: false,
                };
                if let Err(e) = t.adjust(&self.opts.adjust) {
                    log(&self.dir, &format!("no dim, blur or tint ({e})"));
                }
                Ok(t)
            }
        }

        /// The dim, blur and tint again on every screen.
        fn adjust(&self) {
            for t in &self.targets {
                if let Err(e) = t.adjust(&self.opts.adjust) {
                    log(&self.dir, &format!("no dim, blur or tint ({e})"));
                }
            }
            // SAFETY: plain call on the live device.
            if let Err(e) = unsafe { self.dcomp.Commit() } {
                log(&self.dir, &format!("the effects were not shown ({e})"));
            }
        }

        /// Draws the current frame on every screen.
        fn draw(&mut self) {
            if self.video == (0, 0) {
                let (mut w, mut h) = (0u32, 0u32);
                // SAFETY: plain call; fails until the video's size is known.
                if unsafe { self.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h)) }.is_err()
                    || w == 0
                {
                    return;
                }
                self.video = (w, h);
            }
            let black = MFARGB {
                rgbBlue: 0,
                rgbGreen: 0,
                rgbRed: 0,
                rgbAlpha: 255,
            };
            let mut failed = false;
            for t in &mut self.targets {
                let p = place(self.opts.fit, self.video, t.rect, self.all);
                let src = MFVideoNormalizedRect {
                    left: p.src[0],
                    top: p.src[1],
                    right: p.src[2],
                    bottom: p.src[3],
                };
                // The screen's rectangle in the frames' pixels.
                let kx = t.size.0 as f32 / (t.rect[2] - t.rect[0]).max(1) as f32;
                let ky = t.size.1 as f32 / (t.rect[3] - t.rect[1]).max(1) as f32;
                let dst = RECT {
                    left: (p.dst[0] as f32 * kx).round() as i32,
                    top: (p.dst[1] as f32 * ky).round() as i32,
                    right: (p.dst[2] as f32 * kx).round() as i32,
                    bottom: (p.dst[3] as f32 * ky).round() as i32,
                };
                // SAFETY: the target's buffer and views belong to this
                // device; the rectangles are locals.
                unsafe {
                    self.ctx
                        .ClearRenderTargetView(&t.rtv, &[0.0, 0.0, 0.0, 1.0]);
                    let Ok(buffer) = t.swap.GetBuffer::<ID3D11Texture2D>(0) else {
                        continue;
                    };
                    if self
                        .engine
                        .TransferVideoFrame(&buffer, Some(&src), &dst, Some(&black))
                        .is_err()
                    {
                        failed = true;
                        continue;
                    }
                    failed |= t.swap.Present(0, DXGI_PRESENT(0)).is_err();
                    if !t.shown {
                        // The first frame is in: the window shows, over
                        // Windows' picture.
                        let _ = ShowWindow(t.hwnd, SW_SHOWNOACTIVATE);
                        t.shown = true;
                    }
                }
            }
            // SAFETY: a plain question.
            if failed && unsafe { self.device.GetDeviceRemovedReason() }.is_err() {
                // The driver was updated or reset: nothing made on the old
                // device draws again.
                log(&self.dir, "the graphics device was lost: started afresh");
                self.afresh = true;
            }
        }

        /// Whether the video should rest now.
        fn should_pause(&self) -> Option<&'static str> {
            if TOLD.load(Ordering::Relaxed) {
                return Some("VANTA said so");
            }
            if self.opts.pause_battery && on_battery() {
                return Some("on battery");
            }
            if self.opts.pause_fullscreen && game_window::foreground_is_fullscreen() {
                return Some("a full-screen program is in front");
            }
            if self.opts.pause_covered {
                let screens: Vec<[i32; 4]> = self.targets.iter().map(|t| t.rect).collect();
                if vanta::video_pause::covered(&screens) {
                    return Some("a maximised window covers it");
                }
            }
            None
        }

        fn set_paused(&mut self, reason: Option<&str>) {
            let paused = reason.is_some();
            if paused == self.paused {
                return;
            }
            self.paused = paused;
            // A pause would spoil the count.
            self.counting = None;
            debug::log_debug(
                &self.dir,
                &match reason {
                    Some(why) => format!("vanta-video: paused, {why}"),
                    None => "vanta-video: playing".to_owned(),
                },
            );
            // SAFETY: plain calls on the live engine.
            let _ = unsafe {
                if paused {
                    self.engine.Pause()
                } else {
                    self.engine.Play()
                }
            };
        }

        /// Reads the settings again if the file changed; `false` when the
        /// video background was turned off.
        fn reload(&mut self) -> bool {
            let path = settings::settings_path(&self.dir);
            let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            if mtime == self.settings_mtime {
                return true;
            }
            self.settings_mtime = mtime;
            let opts = Options::from(&settings::load_settings(&self.dir));
            if !opts.enabled || opts.path.is_empty() {
                return false;
            }
            if opts == self.opts {
                return true;
            }
            let old = std::mem::replace(&mut self.opts, opts.clone());
            if old.fps_cap != opts.fps_cap {
                self.drawn = 0;
                self.counting = Some(Instant::now());
            }
            let new_file = old.path != opts.path;
            if new_file {
                // Its HDR stays as the player started (VANTA starts a
                // player afresh for a new file).
                self.facts = vanta::video_facts::read(Path::new(&opts.path));
                if let Err(e) = self.load(&opts) {
                    log(&self.dir, &format!("can't open {} ({e})", opts.path));
                }
            } else if let Err(e) = self.apply_sound(&opts) {
                log(&self.dir, &format!("sound settings not applied ({e})"));
            }
            if old.monitor != opts.monitor || old.quality.lines != opts.quality.lines || new_file {
                self.build_targets();
            } else if old.adjust != opts.adjust {
                self.adjust();
            }
            // A new fit shows even while paused.
            self.last_pts = -1;
            if self.paused {
                self.draw();
            }
            true
        }

        /// Puts windows Explorer took away back, or rebuilds them when the
        /// screens changed.
        fn keep_attached(&mut self) {
            // A screen changed: to or from HDR mode, the player starts
            // afresh in the new mode.
            let changed = self.screens.as_ref().is_some_and(|f| {
                // SAFETY: plain call on the factory this player holds.
                !unsafe { f.IsCurrent() }.as_bool()
            });
            if changed {
                // SAFETY: a new factory, read only.
                self.screens = unsafe { CreateDXGIFactory1() }.ok();
                if wants_hdr(&self.opts, self.facts) != self.hdr {
                    debug::log_debug(&self.dir, "vanta-video: a screen's HDR mode changed");
                    self.afresh = true;
                    return;
                }
            }
            let only = only_rect(&self.opts);
            // Another resolution or arrangement moves the windows too.
            let mut screens: Vec<(HMONITOR, [i32; 4])> = monitors()
                .iter()
                .filter(|(_, r, _)| wants(&self.opts, &only, r))
                .map(|(m, r, _)| (*m, [r.left, r.top, r.right, r.bottom]))
                .collect();
            for t in &self.targets {
                if let Some(at) = screens.iter().position(|s| *s == (t.monitor, t.rect)) {
                    screens.swap_remove(at);
                } else {
                    screens.push((t.monitor, t.rect));
                }
            }
            let moved = !screens.is_empty();
            // SAFETY: IsWindow takes any handle.
            let gone = self
                .targets
                .iter()
                .any(|t| !unsafe { IsWindow(Some(t.hwnd)) }.as_bool());
            if gone || moved {
                self.build_targets();
                return;
            }
            for t in &self.targets {
                if !win32_wallpaper::is_attached(t.hwnd.0 as isize)
                    && win32_wallpaper::attach(t.hwnd.0 as isize)
                {
                    debug::log_debug(&self.dir, "vanta-video: put behind the desktop icons");
                    // SAFETY: our own window.
                    let _ = unsafe {
                        SetWindowPos(
                            t.hwnd,
                            Some(HWND_BOTTOM),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        )
                    };
                }
            }
        }

        fn run(mut self, parent: Option<u32>) -> i32 {
            self.settings_mtime = std::fs::metadata(settings::settings_path(&self.dir))
                .and_then(|m| m.modified())
                .ok();
            let mut next_check = Instant::now();
            let mut next_reload = Instant::now();
            let mut next_attach = Instant::now() + Duration::from_secs(1);
            loop {
                let mut msg = MSG::default();
                // SAFETY: the usual message pump for this thread's windows.
                unsafe {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                if self.error.load(Ordering::Relaxed) {
                    log(
                        &self.dir,
                        &format!(
                            "can't play {} (media error {})",
                            self.opts.path,
                            self.error_code.load(Ordering::Relaxed)
                        ),
                    );
                    return 2;
                }
                let now = Instant::now();
                // The settings file is looked at often (one stat), so a
                // slider's change follows the hand.
                if now >= next_reload {
                    next_reload = now + Duration::from_millis(50);
                    if !self.reload() {
                        return 0;
                    }
                }
                if now >= next_check {
                    next_check = now + Duration::from_millis(500);
                    if parent.is_some_and(|pid| !win32_wallpaper::process_alive(pid)) {
                        return 0;
                    }
                    let pause = self.should_pause();
                    self.set_paused(pause);
                }
                if now >= next_attach {
                    next_attach = now + Duration::from_secs(2);
                    self.keep_attached();
                }
                if self.afresh {
                    return 0;
                }
                if self.paused {
                    // The next look at what paused it is half a second
                    // away: nothing follows a hand meanwhile.
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                // SAFETY: plain call on the live engine.
                if let Ok(pts) = unsafe { self.engine.OnVideoStreamTick() } {
                    if pts != self.last_pts {
                        // -1: drawn whatever the cap (new windows, a new
                        // fit).
                        let fresh = self.last_pts < 0;
                        if !fresh && pts > self.last_pts {
                            let step = (pts - self.last_pts) as f64 / 10_000_000.0;
                            if (0.001..0.5).contains(&step) {
                                self.frame_s = self.frame_s * 0.9 + step * 0.1;
                            }
                        }
                        self.last_pts = pts;
                        if fresh {
                            self.pace = Pace::default();
                        }
                        if self.pace.take(pts as f64 / 10_000_000.0, self.opts.fps_cap) {
                            self.draw();
                            self.drawn += 1;
                        }
                        if let Some(from) = self.counting {
                            let s = from.elapsed().as_secs_f64();
                            if s >= 5.0 {
                                debug::log_debug(
                                    &self.dir,
                                    &format!(
                                        "vanta-video: {:.0} frames drawn a second",
                                        f64::from(self.drawn) / s
                                    ),
                                );
                                self.counting = None;
                            }
                        }
                    }
                }
                // About three looks a frame: on time without spinning.
                let nap = (self.frame_s / 3.0).clamp(0.002, 0.02);
                std::thread::sleep(Duration::from_secs_f64(nap));
            }
        }
    }

    pub fn run() {
        let dir = app_data_dir();
        let parent: Option<u32> = std::env::var("TZT_RIG_PARENT_PID")
            .ok()
            .and_then(|v| v.parse().ok());
        let opts = Options::from(&settings::load_settings(&dir));
        if !opts.enabled || opts.path.is_empty() {
            return;
        }
        if !Path::new(&opts.path).is_file() {
            log(&dir, &format!("{} is gone", opts.path));
            std::process::exit(2);
        }
        listen();
        let code = match Player::new(dir.clone(), opts) {
            Ok(player) => player.run(parent),
            Err(e) => {
                log(&dir, &format!("couldn't start ({e})"));
                2
            }
        };
        std::process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use super::{colour_matrix, drawn_size, place, Pace};
    use vanta_core::desktop::Adjust;
    use vanta_core::desktop_background::Fit;

    /// A screen at the desktop's corner, alone.
    fn alone(w: i32, h: i32) -> ([i32; 4], [i32; 4]) {
        ([0, 0, w, h], [0, 0, w, h])
    }

    #[test]
    fn a_resolution_cap_draws_smaller_frames_only_above_it() {
        assert_eq!(drawn_size((2560, 1440), Some(1080)), (1920, 1080));
        assert_eq!(drawn_size((3840, 2160), Some(720)), (1280, 720));
        // A screen not above the cap keeps its size.
        assert_eq!(drawn_size((1920, 1080), Some(1440)), (1920, 1080));
        assert_eq!(drawn_size((1920, 1080), Some(1080)), (1920, 1080));
        assert_eq!(drawn_size((2560, 1440), None), (2560, 1440));
        // A portrait screen counts its shorter side.
        assert_eq!(drawn_size((1440, 2560), Some(1080)), (1080, 1920));
    }

    /// The frames drawn in a second of a video `rate` a second, capped.
    fn drawn(rate: u32, cap: u32) -> usize {
        let mut pace = Pace::default();
        (0..rate * 3)
            .filter(|i| pace.take(f64::from(*i) / f64::from(rate), cap))
            .count()
            / 3
    }

    #[test]
    fn the_frames_drawn_keep_to_the_cap_and_stay_even() {
        assert_eq!(drawn(60, 50), 50);
        assert_eq!(drawn(60, 30), 30);
        assert_eq!(drawn(60, 24), 24);
        assert_eq!(drawn(30, 1), 1);
        // Never more than the video has.
        assert_eq!(drawn(30, 60), 30);
        assert_eq!(drawn(24, 100), 24);
        // 120 a second at the most there is: 100.
        assert_eq!(drawn(120, 100), 100);
        // 60 at 30: every other frame, none two in a row.
        let mut pace = Pace::default();
        let kept: Vec<bool> = (0..12)
            .map(|i| pace.take(f64::from(i) / 60.0, 30))
            .collect();
        assert!(kept.windows(2).all(|w| w[0] != w[1]), "{kept:?}");
        // The video loops: it starts again at once.
        let mut pace = Pace::default();
        assert!(pace.take(9.98, 30));
        assert!(pace.take(0.0, 30));
    }

    #[test]
    fn fill_crops_the_sides_that_stick_out() {
        // A 4:3 video on a 16:9 screen: full width, the top and bottom cut.
        let (s, all) = alone(1920, 1080);
        let p = place(Fit::Fill, (1440, 1080), s, all);
        assert_eq!(p.dst, [0, 0, 1920, 1080]);
        assert_eq!(p.src[0], 0.0);
        assert!((p.src[1] - 0.125).abs() < 1e-4, "{p:?}");
        assert!((p.src[3] - 0.875).abs() < 1e-4, "{p:?}");
    }

    #[test]
    fn fit_shows_all_of_it_with_bars() {
        let (s, all) = alone(1920, 1080);
        let p = place(Fit::Fit, (1440, 1080), s, all);
        assert_eq!(p.src, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(p.dst, [240, 0, 1680, 1080]);
    }

    #[test]
    fn stretch_covers_the_screen() {
        let (s, all) = alone(2560, 1440);
        let p = place(Fit::Stretch, (640, 480), s, all);
        assert_eq!(p.src, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(p.dst, [0, 0, 2560, 1440]);
    }

    #[test]
    fn center_keeps_its_own_size() {
        let (s, all) = alone(1920, 1080);
        let p = place(Fit::Center, (1280, 720), s, all);
        assert_eq!(p.src, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(p.dst, [320, 180, 1600, 900]);
        // Larger than the screen: the middle of it.
        let p = place(Fit::Center, (3840, 2160), s, all);
        assert_eq!(p.dst, [0, 0, 1920, 1080]);
        assert!(
            (p.src[0] - 0.25).abs() < 1e-4 && (p.src[2] - 0.75).abs() < 1e-4,
            "{p:?}"
        );
    }

    #[test]
    fn the_same_shape_fills_exactly() {
        let (s, all) = alone(2560, 1440);
        let p = place(Fit::Fill, (3840, 2160), s, all);
        assert_eq!(p.src, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(p.dst, [0, 0, 2560, 1440]);
    }

    #[test]
    fn across_all_screens_each_shows_its_part() {
        // Two 1920×1080 screens side by side and a 32:9 video: the left
        // screen the left half, the right one the right half.
        let all = [0, 0, 3840, 1080];
        let left = place(Fit::Span, (3840, 1080), [0, 0, 1920, 1080], all);
        let right = place(Fit::Span, (3840, 1080), [1920, 0, 3840, 1080], all);
        assert_eq!(left.src, [0.0, 0.0, 0.5, 1.0]);
        assert_eq!(right.src, [0.5, 0.0, 1.0, 1.0]);
        assert_eq!(right.dst, [0, 0, 1920, 1080]);
        // A 16:9 video over them: its middle band, cut top and bottom.
        let left = place(Fit::Span, (1920, 1080), [0, 0, 1920, 1080], all);
        assert!((left.src[1] - 0.25).abs() < 1e-4, "{left:?}");
        assert!((left.src[3] - 0.75).abs() < 1e-4, "{left:?}");
        assert_eq!((left.src[0], left.src[2]), (0.0, 0.5));
    }

    /// The matrix applied to a colour (0–1), as Direct2D applies it.
    fn apply(m: &[f32; 20], c: [f32; 3]) -> [f32; 3] {
        let v = [c[0], c[1], c[2], 1.0];
        let mut out = [0.0; 3];
        for (o, slot) in out.iter_mut().enumerate() {
            *slot = (0..4).map(|i| v[i] * m[i * 4 + o]).sum::<f32>() + m[16 + o];
        }
        out
    }

    #[test]
    fn the_dim_and_tint_are_the_pictures_sums() {
        // `desktop_copy::adjusted`: v += (tint - v) * amount; v *= 1 - dim.
        let adjust = Adjust {
            dim: 0.25,
            blur: 0.0,
            tint: Some(([255, 0, 102], 0.5)),
        };
        let m = colour_matrix(&adjust);
        let out = apply(&m, [0.2, 0.6, 1.0]);
        let want = |v: f32, t: f32| (v + (t - v) * 0.5) * 0.75;
        let expected = [want(0.2, 1.0), want(0.6, 0.0), want(1.0, 0.4)];
        for (o, e) in out.iter().zip(expected) {
            assert!((o - e).abs() < 1e-5, "{out:?} {expected:?}");
        }
        // Nothing: the colour as it is.
        let m = colour_matrix(&Adjust::default());
        assert_eq!(apply(&m, [0.2, 0.6, 1.0]), [0.2, 0.6, 1.0]);
    }
}
