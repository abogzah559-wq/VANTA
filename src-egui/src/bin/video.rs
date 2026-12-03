//! `vanta-video` — plays a video as the desktop background.
//!
//! Started and watched by the main `vanta` app while a video background is
//! on (`video_supervisor`). One borderless window per screen is put into the
//! desktop's `WorkerW` — behind the icons, and behind the dashboard in
//! wallpaper mode — and Windows' Media Engine decodes the video on the GPU
//! straight into each window's swap chain, so a video background costs about
//! as much as watching the same video in a player. It decodes once, however
//! many screens show it.
//!
//! The video pauses on its own while a full-screen program or a maximised
//! window is in front, or on battery (each can be turned off), and every
//! option applies within a second of being saved: the settings file is read
//! again when it changes.
//!
//! The process exits when the main app is gone, when the video can't be
//! played (the app then shows the problem and stops restarting it), or when
//! the video background is turned off.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(unsafe_code)]

/// Where the video goes on a screen: the part of the video shown
/// (`[left, top, right, bottom]`, 0–1) and the rectangle of the screen it
/// covers (px).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placement {
    src: [f32; 4],
    dst: [i32; 4],
}

/// The [`Placement`] of a `video`-sized video on a `screen`-sized screen
/// for a fit (`Settings::video_wallpaper_fit`).
fn place(fit: &str, video: (u32, u32), screen: (u32, u32)) -> Placement {
    let (vw, vh) = (video.0.max(1) as f32, video.1.max(1) as f32);
    let (sw, sh) = (screen.0.max(1) as f32, screen.1.max(1) as f32);
    let whole = [0, 0, screen.0 as i32, screen.1 as i32];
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
        "stretch" => Placement {
            src: [0.0, 0.0, 1.0, 1.0],
            dst: whole,
        },
        "fit" => {
            let k = (sw / vw).min(sh / vh);
            centred(vw * k, vh * k, [0.0, 0.0, 1.0, 1.0])
        }
        "center" => {
            // Its own size, cropped where it is larger than the screen.
            let (w, h) = (vw.min(sw), vh.min(sh));
            centred(w, h, centre(w / vw, h / vh))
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

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    win::run();
}

#[cfg(windows)]
mod win {
    use super::{place, Placement};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime};

    use tzt_core::{debug, settings};
    use tzt_rig::{game_window, win32_wallpaper};
    use windows::core::{implement, s, w, Interface, BSTR, PCSTR, PCWSTR};
    use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D::{
        ID3DBlob, D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11BlendState, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
        ID3D11PixelShader, ID3D11RenderTargetView, ID3D11Texture2D, ID3D11VertexShader,
        D3D11_BLEND_DESC, D3D11_BLEND_INV_BLEND_FACTOR, D3D11_BLEND_OP_ADD, D3D11_BLEND_ZERO,
        D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SDK_VERSION,
        D3D11_VIEWPORT,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory2, IDXGIFactory2, IDXGIOutput, IDXGISwapChain1, DXGI_CREATE_FACTORY_FLAGS,
        DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD,
        DXGI_USAGE_RENDER_TARGET_OUTPUT,
    };
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
        MONITOR_DEFAULTTONULL,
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
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
        IsWindow, IsZoomed, PeekMessageW, RegisterClassW, SetWindowPos, ShowWindow,
        TranslateMessage, HWND_BOTTOM, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    const CLASS: PCWSTR = w!("VantaVideo");

    fn app_data_dir() -> PathBuf {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(appdata).join("com.vanta.app")
    }

    fn log(dir: &Path, message: &str) {
        debug::append_debug_log(dir, &format!("vanta-video: {message}"));
    }

    /// What the player takes from the settings.
    #[derive(Clone, PartialEq)]
    struct Options {
        enabled: bool,
        path: String,
        fit: String,
        /// The custom framing, when `fit` is "custom".
        view: Option<tzt_core::desktop_background::View>,
        /// Plays on this screen only (Windows' monitor id).
        monitor: Option<String>,
        all_screens: bool,
        muted: bool,
        volume: f64,
        speed: f64,
        fps_cap: u32,
        pause_fullscreen: bool,
        pause_covered: bool,
        pause_battery: bool,
        dim: f32,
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
            use tzt_core::desktop_background::Fit;
            // Started for a video the profile's background chose: that
            // video, framed as the background's fit says.
            let given = arg("--path");
            let bg = s.desktop_background.as_ref().filter(|_| given.is_some());
            let monitor = arg("--monitor");
            let (fit, view) =
                match bg.map(|b| (b.fit, b.view_for(monitor.as_deref().unwrap_or("")))) {
                    Some((Fit::Fit, _)) => ("fit".to_owned(), None),
                    Some((Fit::Stretch, _)) => ("stretch".to_owned(), None),
                    Some((Fit::Center, _)) => ("center".to_owned(), None),
                    Some((Fit::Custom, v)) => ("custom".to_owned(), Some(v)),
                    Some(_) => ("fill".to_owned(), None),
                    None => (s.video_wallpaper_fit.clone(), None),
                };
            Self {
                enabled: given.is_some() || s.video_wallpaper_enabled,
                path: given.unwrap_or_else(|| s.video_wallpaper_path.clone()),
                fit,
                view,
                monitor,
                all_screens: s.video_wallpaper_screens != "main",
                muted: s.video_wallpaper_muted,
                volume: s.video_wallpaper_volume.clamp(0.0, 1.0),
                speed: s.video_wallpaper_speed.clamp(0.25, 2.0),
                fps_cap: s.video_wallpaper_fps_cap,
                pause_fullscreen: s.video_wallpaper_pause_fullscreen,
                pause_covered: s.video_wallpaper_pause_covered,
                pause_battery: s.video_wallpaper_pause_battery,
                dim: s.video_wallpaper_dim.clamp(0.0, 0.8) as f32,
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

    /// One screen's window.
    struct Target {
        hwnd: HWND,
        monitor: HMONITOR,
        swap: IDXGISwapChain1,
        rtv: ID3D11RenderTargetView,
        size: (u32, u32),
    }

    impl Drop for Target {
        fn drop(&mut self) {
            // SAFETY: our own window, destroyed once.
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }

    /// The shader pair that darkens the frame (`Options::dim`): a triangle
    /// over the whole target, blended by the blend factor.
    struct Dimmer {
        vs: ID3D11VertexShader,
        ps: ID3D11PixelShader,
        blend: ID3D11BlendState,
    }

    const DIM_HLSL: &str = "float4 vs(uint id : SV_VertexID) : SV_Position {\n\
        float2 uv = float2((id << 1) & 2, id & 2);\n\
        return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);\n\
    }\n\
    float4 ps() : SV_Target { return float4(0, 0, 0, 1); }\n";

    fn compile(entry: PCSTR, target: PCSTR) -> windows::core::Result<Vec<u8>> {
        let mut code: Option<ID3DBlob> = None;
        // SAFETY: the source is a valid buffer of the length passed; the
        // names are static NUL-terminated strings.
        unsafe {
            D3DCompile(
                DIM_HLSL.as_ptr().cast(),
                DIM_HLSL.len(),
                PCSTR::null(),
                None,
                None,
                entry,
                target,
                0,
                0,
                &mut code,
                None,
            )?;
        }
        let code =
            code.ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(-1)))?;
        // SAFETY: the blob owns this many bytes at this pointer.
        Ok(unsafe {
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
        }
        .to_vec())
    }

    impl Dimmer {
        fn new(device: &ID3D11Device) -> windows::core::Result<Self> {
            let vs_code = compile(s!("vs"), s!("vs_4_0"))?;
            let ps_code = compile(s!("ps"), s!("ps_4_0"))?;
            let mut vs = None;
            let mut ps = None;
            let mut blend = None;
            let mut desc = D3D11_BLEND_DESC::default();
            desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ZERO,
                DestBlend: D3D11_BLEND_INV_BLEND_FACTOR,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ZERO,
                DestBlendAlpha: D3D11_BLEND_INV_BLEND_FACTOR,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            // SAFETY: valid bytecode and descriptions; the out-pointers are
            // locals.
            unsafe {
                device.CreateVertexShader(&vs_code, None, Some(&mut vs))?;
                device.CreatePixelShader(&ps_code, None, Some(&mut ps))?;
                device.CreateBlendState(&desc, Some(&mut blend))?;
            }
            let missing = || windows::core::Error::from_hresult(windows::core::HRESULT(-1));
            Ok(Self {
                vs: vs.ok_or_else(missing)?,
                ps: ps.ok_or_else(missing)?,
                blend: blend.ok_or_else(missing)?,
            })
        }

        fn draw(
            &self,
            ctx: &ID3D11DeviceContext,
            rtv: &ID3D11RenderTargetView,
            size: (u32, u32),
            amount: f32,
        ) {
            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: size.0 as f32,
                Height: size.1 as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            // SAFETY: every object belongs to the same device.
            unsafe {
                ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                ctx.OMSetBlendState(&self.blend, Some(&[amount; 4]), u32::MAX);
                ctx.RSSetViewports(Some(&[viewport]));
                ctx.IASetInputLayout(None);
                ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                ctx.VSSetShader(&self.vs, None);
                ctx.PSSetShader(&self.ps, None);
                ctx.Draw(3, 0);
                ctx.OMSetRenderTargets(None, None);
            }
        }
    }

    struct Player {
        dir: PathBuf,
        device: ID3D11Device,
        ctx: ID3D11DeviceContext,
        factory: IDXGIFactory2,
        engine: IMFMediaEngine,
        error: Arc<AtomicBool>,
        error_code: Arc<AtomicU32>,
        dimmer: Option<Dimmer>,
        opts: Options,
        targets: Vec<Target>,
        video: (u32, u32),
        last_pts: i64,
        last_draw: Instant,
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
        // WM_ERASEBKGND: the swap chain paints the window.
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

                let mut device = None;
                let mut ctx = None;
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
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
                let missing = || windows::core::Error::from_hresult(windows::core::HRESULT(-1));
                let device: ID3D11Device = device.ok_or_else(missing)?;
                let ctx: ID3D11DeviceContext = ctx.ok_or_else(missing)?;
                // The Media Engine uses the device from its own threads.
                let _ = device
                    .cast::<ID3D11Multithread>()?
                    .SetMultithreadProtected(true);

                let mut token = 0u32;
                let mut manager: Option<IMFDXGIDeviceManager> = None;
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let manager = manager.ok_or_else(missing)?;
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
                let attrs = attrs.ok_or_else(missing)?;
                attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
                attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
                attrs.SetUINT32(
                    &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                    DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
                )?;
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

                let dimmer = match Dimmer::new(&device) {
                    Ok(d) => Some(d),
                    Err(e) => {
                        log(&dir, &format!("no dimming ({e})"));
                        None
                    }
                };
                let dxgi: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
                let mut player = Self {
                    dir,
                    device,
                    ctx,
                    factory: dxgi,
                    engine,
                    error,
                    error_code,
                    dimmer,
                    opts: opts.clone(),
                    targets: Vec::new(),
                    video: (0, 0),
                    last_pts: -1,
                    last_draw: Instant::now(),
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

        fn apply_sound(&self, opts: &Options) -> windows::core::Result<()> {
            // SAFETY: plain calls on the live engine.
            unsafe {
                self.engine.SetMuted(opts.muted)?;
                self.engine.SetVolume(opts.volume)?;
                self.engine.SetDefaultPlaybackRate(opts.speed)?;
                self.engine.SetPlaybackRate(opts.speed)?;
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
            let only = self.only_rect();
            for (monitor, r, main) in screens {
                if !self.wants(&only, &r, main) {
                    continue;
                }
                match self.target(monitor, r) {
                    Ok(t) => self.targets.push(t),
                    Err(e) => log(&self.dir, &format!("no window for a screen ({e})")),
                }
            }
            // Draw the current frame into the new windows at once.
            self.last_pts = -1;
        }

        /// The one screen this player is for, as Windows places it.
        fn only_rect(&self) -> Option<[i32; 4]> {
            let id = self.opts.monitor.as_ref()?;
            tzt_core::desktop_background::screens()
                .into_iter()
                .find(|s| &s.id == id)
                .map(|s| s.rect)
        }

        /// Whether a screen gets a window: the one screen it is for, or
        /// every screen (the main one only when set so).
        fn wants(&self, only: &Option<[i32; 4]>, r: &RECT, main: bool) -> bool {
            match (&self.opts.monitor, only) {
                (Some(_), Some(o)) => *o == [r.left, r.top, r.right, r.bottom],
                (Some(_), None) => false,
                (None, _) => self.opts.all_screens || main,
            }
        }

        fn target(&self, monitor: HMONITOR, r: RECT) -> windows::core::Result<Target> {
            let (w, h) = (
                (r.right - r.left).max(1) as u32,
                (r.bottom - r.top).max(1) as u32,
            );
            // SAFETY: the class is registered; every handle created is owned
            // by the returned target.
            unsafe {
                let hinstance = GetModuleHandleW(None)?;
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    CLASS,
                    w!("VANTA Video"),
                    WS_POPUP,
                    r.left,
                    r.top,
                    w as i32,
                    h as i32,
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
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: w,
                    Height: h,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                    ..Default::default()
                };
                let swap = match self.factory.CreateSwapChainForHwnd(
                    &self.device,
                    hwnd,
                    &desc,
                    None,
                    None::<&IDXGIOutput>,
                ) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = DestroyWindow(hwnd);
                        return Err(e);
                    }
                };
                let buffer: ID3D11Texture2D = swap.GetBuffer(0)?;
                let mut rtv = None;
                self.device
                    .CreateRenderTargetView(&buffer, None, Some(&mut rtv))?;
                let rtv = rtv.ok_or_else(|| {
                    windows::core::Error::from_hresult(windows::core::HRESULT(-1))
                })?;
                Ok(Target {
                    hwnd,
                    monitor,
                    swap,
                    rtv,
                    size: (w, h),
                })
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
            for t in &self.targets {
                let p = match self.opts.view.filter(|_| self.opts.fit == "custom") {
                    Some(v) => Placement {
                        src: v.crop(
                            (self.video.0 as f32, self.video.1 as f32),
                            (t.size.0 as f32, t.size.1 as f32),
                        ),
                        dst: [0, 0, t.size.0 as i32, t.size.1 as i32],
                    },
                    None => place(&self.opts.fit, self.video, t.size),
                };
                let src = MFVideoNormalizedRect {
                    left: p.src[0],
                    top: p.src[1],
                    right: p.src[2],
                    bottom: p.src[3],
                };
                let dst = RECT {
                    left: p.dst[0],
                    top: p.dst[1],
                    right: p.dst[2],
                    bottom: p.dst[3],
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
                        continue;
                    }
                    if self.opts.dim > 0.0 {
                        if let Some(d) = &self.dimmer {
                            d.draw(&self.ctx, &t.rtv, t.size, self.opts.dim);
                        }
                    }
                    let _ = t.swap.Present(0, DXGI_PRESENT(0));
                }
            }
            self.last_draw = Instant::now();
        }

        /// Whether the video should rest now.
        fn should_pause(&self) -> Option<&'static str> {
            if self.opts.pause_battery && on_battery() {
                return Some("on battery");
            }
            if self.opts.pause_fullscreen && game_window::foreground_is_fullscreen() {
                return Some("a full-screen program is in front");
            }
            if self.opts.pause_covered && !self.targets.is_empty() {
                // SAFETY: plain queries on the window in front.
                let covered = unsafe {
                    let front = GetForegroundWindow();
                    !front.is_invalid() && IsZoomed(front).as_bool() && {
                        let m = MonitorFromWindow(front, MONITOR_DEFAULTTONULL);
                        // Only when it covers every screen the video is on.
                        self.targets.iter().all(|t| t.monitor == m)
                    }
                };
                if covered {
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
            if old.path != opts.path {
                if let Err(e) = self.load(&opts) {
                    log(&self.dir, &format!("can't open {} ({e})", opts.path));
                }
            } else if let Err(e) = self.apply_sound(&opts) {
                log(&self.dir, &format!("sound settings not applied ({e})"));
            }
            if old.all_screens != opts.all_screens || old.monitor != opts.monitor {
                self.build_targets();
            }
            // A new fit or dimming shows even while paused.
            self.last_pts = -1;
            if self.paused {
                self.draw();
            }
            true
        }

        /// Puts windows Explorer took away back, or rebuilds them when the
        /// screens changed.
        fn keep_attached(&mut self) {
            let only = self.only_rect();
            let count = monitors()
                .iter()
                .filter(|(_, r, main)| self.wants(&only, r, *main))
                .count();
            // SAFETY: IsWindow takes any handle.
            let gone = self
                .targets
                .iter()
                .any(|t| !unsafe { IsWindow(Some(t.hwnd)) }.as_bool());
            if gone || count != self.targets.len() {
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
                // The settings file is looked at often (one stat), so framing
                // the video by hand follows the hand live.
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
                if self.paused {
                    std::thread::sleep(Duration::from_millis(40));
                    continue;
                }
                // SAFETY: plain call on the live engine.
                if let Ok(pts) = unsafe { self.engine.OnVideoStreamTick() } {
                    let capped = self.opts.fps_cap > 0
                        && self.last_draw.elapsed().as_secs_f64()
                            < 1.0 / f64::from(self.opts.fps_cap);
                    if pts != self.last_pts && !capped {
                        if self.last_pts >= 0 && pts > self.last_pts {
                            let step = (pts - self.last_pts) as f64 / 10_000_000.0;
                            if (0.001..0.5).contains(&step) {
                                self.frame_s = self.frame_s * 0.9 + step * 0.1;
                            }
                        }
                        self.last_pts = pts;
                        self.draw();
                    }
                }
                // About three looks a frame: on time without spinning.
                let nap = (self.frame_s / self.opts.speed / 3.0).clamp(0.002, 0.02);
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
    use super::place;

    #[test]
    fn fill_crops_the_sides_that_stick_out() {
        // A 4:3 video on a 16:9 screen: full width, the top and bottom cut.
        let p = place("fill", (1440, 1080), (1920, 1080));
        assert_eq!(p.dst, [0, 0, 1920, 1080]);
        assert_eq!(p.src[0], 0.0);
        assert!((p.src[1] - 0.125).abs() < 1e-4, "{p:?}");
        assert!((p.src[3] - 0.875).abs() < 1e-4, "{p:?}");
    }

    #[test]
    fn fit_shows_all_of_it_with_bars() {
        let p = place("fit", (1440, 1080), (1920, 1080));
        assert_eq!(p.src, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(p.dst, [240, 0, 1680, 1080]);
    }

    #[test]
    fn stretch_covers_the_screen() {
        let p = place("stretch", (640, 480), (2560, 1440));
        assert_eq!(p.src, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(p.dst, [0, 0, 2560, 1440]);
    }

    #[test]
    fn center_keeps_its_own_size() {
        let p = place("center", (1280, 720), (1920, 1080));
        assert_eq!(p.src, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(p.dst, [320, 180, 1600, 900]);
        // Larger than the screen: the middle of it.
        let p = place("center", (3840, 2160), (1920, 1080));
        assert_eq!(p.dst, [0, 0, 1920, 1080]);
        assert!(
            (p.src[0] - 0.25).abs() < 1e-4 && (p.src[2] - 0.75).abs() < 1e-4,
            "{p:?}"
        );
    }

    #[test]
    fn the_same_shape_fills_exactly() {
        let p = place("fill", (3840, 2160), (2560, 1440));
        assert_eq!(p.src, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(p.dst, [0, 0, 2560, 1440]);
    }
}
