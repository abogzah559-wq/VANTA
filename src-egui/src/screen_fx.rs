//! The screen filter's effects beyond colour: sharpen, details, vignette
//! and film grain, drawn by the graphics card over the whole screen.
//!
//! Colour goes through Windows' own filter (`screen_color`) and costs
//! nothing. These four need a shader:
//!
//! - Vignette and grain only darken or speckle what is there: one clear
//!   window over the screen, drawn by DirectComposition. Next to free.
//! - Sharpen and details must see the picture: the screen is read through
//!   desktop duplication and drawn again, sharpened, over itself. That
//!   costs the graphics card about 1–2 % and the picture one frame; the
//!   window keeps out of screen captures (it would read itself).
//!
//! One thread per screen; all of it stops when every effect is at zero.

#![allow(unsafe_code)]

use std::sync::{Arc, Mutex, OnceLock};

/// The four effects, 0 (off) to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Fx {
    pub sharpen: f32,
    pub details: f32,
    pub vignette: f32,
    pub grain: f32,
}

impl Fx {
    fn any(&self) -> bool {
        self.sharpen > 0.005 || self.details > 0.005 || self.vignette > 0.005 || self.grain > 0.005
    }

    /// Whether the screen's picture is needed (sharpen or details).
    fn reads_screen(&self) -> bool {
        self.sharpen > 0.005 || self.details > 0.005
    }
}

struct Shared {
    fx: Mutex<Fx>,
    running: Mutex<bool>,
}

fn shared() -> &'static Arc<Shared> {
    static S: OnceLock<Arc<Shared>> = OnceLock::new();
    S.get_or_init(|| {
        Arc::new(Shared {
            fx: Mutex::new(Fx::default()),
            running: Mutex::new(false),
        })
    })
}

/// Sets the effects; cheap enough to call every frame. The screens'
/// threads start on the first effect and end when all are back at zero.
pub fn apply(fx: Fx) {
    let s = shared();
    *s.fx
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = fx;
    if !fx.any() {
        return;
    }
    let mut running = s
        .running
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *running {
        return;
    }
    *running = true;
    #[cfg(windows)]
    {
        let count = win::screens();
        let alive = Arc::new(std::sync::atomic::AtomicUsize::new(count));
        for i in 0..count {
            let s = Arc::clone(s);
            let alive = Arc::clone(&alive);
            let _ = std::thread::Builder::new()
                .name(format!("screen-fx-{i}"))
                .spawn(move || {
                    let _ = win::run(i, &s);
                    if alive.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1 {
                        *s.running
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = false;
                    }
                });
        }
        if count == 0 {
            *running = false;
        }
    }
}

const SHADER: &str = r#"
Texture2D src : register(t0);
SamplerState smp : register(s0);
cbuffer P : register(b0) {
    float sharpen; float details; float vignette; float grain;
    float2 texel; float time; float use_src;
    float aspect; float3 pad;
};
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
V vs(uint id : SV_VertexID) {
    V o;
    o.uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(o.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}
float luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }
float hash(float2 p) {
    p = frac(p * float2(443.897, 441.423));
    p += dot(p, p.yx + 19.19);
    return frac((p.x + p.y) * p.x);
}
float4 ps(V i) : SV_Target {
    float2 uv = i.uv;
    // Vignette: a soft darkening towards the corners.
    float2 d = (uv - 0.5) * float2(aspect, 1.0);
    float r = length(d) / length(float2(aspect, 1.0) * 0.5);
    float v = smoothstep(0.42, 1.08, r) * vignette * 0.85;
    // Grain: fine noise, new every frame.
    float g = (hash(i.pos.xy + frac(time) * 913.7) - 0.5) * grain * 0.16;
    if (use_src > 0.5) {
        float3 c = src.SampleLevel(smp, uv, 0).rgb;
        float3 n = src.SampleLevel(smp, uv + float2(0, -texel.y), 0).rgb;
        float3 s = src.SampleLevel(smp, uv + float2(0, texel.y), 0).rgb;
        float3 e = src.SampleLevel(smp, uv + float2(texel.x, 0), 0).rgb;
        float3 w = src.SampleLevel(smp, uv + float2(-texel.x, 0), 0).rgb;
        // Contrast-adaptive sharpening: strong on soft edges, gentle where
        // the picture already has contrast (no halos).
        float3 mn = min(c, min(min(n, s), min(e, w)));
        float3 mx = max(c, max(max(n, s), max(e, w)));
        float3 amp = sqrt(saturate(min(mn, 1.0 - mx) / max(mx, 1e-4)));
        float3 wgt = -amp * lerp(0.0, 0.2, sharpen);
        float3 sharp = (c + (n + s + e + w) * wgt) / (1.0 + 4.0 * wgt);
        // Details: local contrast against a wider blur.
        float2 rr = texel * 6.0;
        float3 blur = (
            src.SampleLevel(smp, uv + float2(rr.x, 0), 0).rgb +
            src.SampleLevel(smp, uv - float2(rr.x, 0), 0).rgb +
            src.SampleLevel(smp, uv + float2(0, rr.y), 0).rgb +
            src.SampleLevel(smp, uv - float2(0, rr.y), 0).rgb +
            src.SampleLevel(smp, uv + rr * 0.7, 0).rgb +
            src.SampleLevel(smp, uv - rr * 0.7, 0).rgb +
            src.SampleLevel(smp, uv + float2(rr.x, -rr.y) * 0.7, 0).rgb +
            src.SampleLevel(smp, uv + float2(-rr.x, rr.y) * 0.7, 0).rgb) / 8.0;
        float local = luma(sharp) - luma(blur);
        float3 outc = sharp + local * details * 1.4;
        outc = outc * (1.0 - v) + g;
        return float4(saturate(outc), 1.0);
    }
    // Over the screen: black for the vignette, light or dark specks.
    float add = max(g, 0.0);
    float dark = saturate(v + max(-g, 0.0));
    return float4(add, add, add, dark);
}
"#;

#[cfg(windows)]
mod win {
    use super::{Fx, Shared, SHADER};
    use std::time::{Duration, Instant};
    use windows::core::{s, w, Interface, PCSTR};
    use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D::{
        ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_UNKNOWN,
        D3D_FEATURE_LEVEL_11_0,
    };
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::DirectComposition::{
        DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
    };
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// The screens attached to the desktop, in DXGI's order.
    fn outputs() -> Vec<(IDXGIAdapter1, IDXGIOutput1, RECT)> {
        let mut out = Vec::new();
        // SAFETY: plain DXGI enumeration.
        unsafe {
            let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
                return out;
            };
            let mut a = 0;
            while let Ok(adapter) = factory.EnumAdapters1(a) {
                let mut o = 0;
                while let Ok(output) = adapter.EnumOutputs(o) {
                    if let Ok(desc) = output.GetDesc() {
                        if desc.AttachedToDesktop.as_bool() {
                            if let Ok(o1) = output.cast::<IDXGIOutput1>() {
                                out.push((adapter.clone(), o1, desc.DesktopCoordinates));
                            }
                        }
                    }
                    o += 1;
                }
                a += 1;
            }
        }
        out
    }

    pub fn screens() -> usize {
        outputs().len()
    }

    extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            // Clicks go through to what is under it.
            WM_NCHITTEST => LRESULT(-1),
            // SAFETY: default handling.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    fn compile(entry: PCSTR, target: PCSTR) -> windows::core::Result<ID3DBlob> {
        let mut blob = None;
        let mut errors = None;
        // SAFETY: the source lives for the call; out blobs owned after.
        unsafe {
            D3DCompile(
                SHADER.as_ptr().cast(),
                SHADER.len(),
                None,
                None,
                None,
                entry,
                target,
                0,
                0,
                &mut blob,
                Some(&mut errors),
            )?;
        }
        blob.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
    }

    fn bytes(b: &ID3DBlob) -> &[u8] {
        // SAFETY: the blob's own pointer and size.
        unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast(), b.GetBufferSize()) }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Params {
        sharpen: f32,
        details: f32,
        vignette: f32,
        grain: f32,
        texel: [f32; 2],
        time: f32,
        use_src: f32,
        aspect: f32,
        pad: [f32; 3],
    }

    /// Draws the effects over screen `index` until they are all off.
    pub fn run(index: usize, shared: &Shared) -> windows::core::Result<()> {
        let Some((adapter, output, rect)) = outputs().into_iter().nth(index) else {
            return Ok(());
        };
        let (w, h) = (
            (rect.right - rect.left) as u32,
            (rect.bottom - rect.top) as u32,
        );
        // SAFETY: plain D3D11 / DComp / Win32 set-up; every object is
        // owned by this function and released when it returns.
        unsafe {
            let mut device = None;
            let mut ctx = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
            let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
            let ctx: ID3D11DeviceContext = ctx.ok_or_else(windows::core::Error::empty)?;

            // The window: on top of everything, clear, never takes a click.
            let inst = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: inst.into(),
                lpszClassName: w!("VantaScreenFx"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED
                    | WS_EX_NOREDIRECTIONBITMAP,
                w!("VantaScreenFx"),
                w!("VANTA screen effects"),
                WS_POPUP,
                rect.left,
                rect.top,
                w as i32,
                h as i32,
                None,
                None,
                Some(inst.into()),
                None,
            )?;
            let _ = SetLayeredWindowAttributes(
                hwnd,
                windows::Win32::Foundation::COLORREF(0),
                255,
                LWA_ALPHA,
            );

            let dxgi: IDXGIDevice = device.cast()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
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
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let chain = factory.CreateSwapChainForComposition(&device, &desc, None)?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target: IDCompositionTarget = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual: IDCompositionVisual = dcomp.CreateVisual()?;
            visual.SetContent(&chain)?;
            target.SetRoot(&visual)?;
            dcomp.Commit()?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            let vs_blob = compile(s!("vs"), s!("vs_5_0"))?;
            let ps_blob = compile(s!("ps"), s!("ps_5_0"))?;
            let mut vs = None;
            device.CreateVertexShader(bytes(&vs_blob), None, Some(&mut vs))?;
            let mut ps = None;
            device.CreatePixelShader(bytes(&ps_blob), None, Some(&mut ps))?;
            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<Params>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let mut cb = None;
            device.CreateBuffer(&cb_desc, None, Some(&mut cb))?;
            let cb = cb.ok_or_else(windows::core::Error::empty)?;
            let samp_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut samp = None;
            device.CreateSamplerState(&samp_desc, Some(&mut samp))?;
            // The latest picture of the screen (when sharpening).
            let tex_desc = D3D11_TEXTURE2D_DESC {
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
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            };
            let mut latest = None;
            device.CreateTexture2D(&tex_desc, None, Some(&mut latest))?;
            let latest = latest.ok_or_else(windows::core::Error::empty)?;
            let mut srv = None;
            device.CreateShaderResourceView(&latest, None, Some(&mut srv))?;

            let mut dup: Option<IDXGIOutputDuplication> = None;
            let mut excluded = false;
            let start = Instant::now();
            let mut last_drawn: Option<Fx> = None;
            let mut have_picture = false;
            loop {
                // Messages of this thread's window.
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let fx = *shared
                    .fx
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !fx.any() {
                    break;
                }
                let reads = fx.reads_screen();
                // Sharpening reads the screen: the window must stay out of
                // what it reads.
                if reads != excluded {
                    let aff = if reads {
                        WDA_EXCLUDEFROMCAPTURE
                    } else {
                        WDA_NONE
                    };
                    let _ = SetWindowDisplayAffinity(hwnd, aff);
                    excluded = reads;
                    have_picture = false;
                }
                let mut fresh = false;
                if reads {
                    if dup.is_none() {
                        dup = output.DuplicateOutput(&device).ok();
                    }
                    if let Some(d) = &dup {
                        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                        let mut res: Option<IDXGIResource> = None;
                        match d.AcquireNextFrame(16, &mut info, &mut res) {
                            Ok(()) => {
                                if info.LastPresentTime != 0 {
                                    if let Some(r) = &res {
                                        if let Ok(t) = r.cast::<ID3D11Texture2D>() {
                                            ctx.CopyResource(&latest, &t);
                                            fresh = true;
                                            have_picture = true;
                                        }
                                    }
                                }
                                let _ = d.ReleaseFrame();
                            }
                            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                            Err(_) => dup = None,
                        }
                    } else {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                } else {
                    dup = None;
                }
                // What needs drawing: a new picture, grain (moves), or a
                // change of settings.
                let animate = fx.grain > 0.005;
                let changed = last_drawn != Some(fx);
                if !(fresh || changed || (animate && !reads)) {
                    if !reads {
                        std::thread::sleep(Duration::from_millis(40));
                    }
                    continue;
                }
                if reads && !have_picture {
                    continue;
                }
                let params = Params {
                    sharpen: fx.sharpen,
                    details: fx.details,
                    vignette: fx.vignette,
                    grain: fx.grain,
                    texel: [1.0 / w as f32, 1.0 / h as f32],
                    time: start.elapsed().as_secs_f32(),
                    use_src: if reads { 1.0 } else { 0.0 },
                    aspect: w as f32 / h.max(1) as f32,
                    pad: [0.0; 3],
                };
                ctx.UpdateSubresource(&cb, 0, None, (&params as *const Params).cast(), 0, 0);
                let back: ID3D11Texture2D = chain.GetBuffer(0)?;
                let mut rtv = None;
                device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
                let rtv = rtv.ok_or_else(windows::core::Error::empty)?;
                ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                ctx.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 0.0]);
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    Width: w as f32,
                    Height: h as f32,
                    MaxDepth: 1.0,
                    ..Default::default()
                }]));
                ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                ctx.VSSetShader(vs.as_ref(), None);
                ctx.PSSetShader(ps.as_ref(), None);
                ctx.PSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
                ctx.PSSetShaderResources(0, Some(&[srv.clone()]));
                ctx.PSSetSamplers(0, Some(&[samp.clone()]));
                ctx.Draw(3, 0);
                let _ = chain.Present(1, DXGI_PRESENT(0));
                last_drawn = Some(fx);
                if !reads && animate {
                    // Grain at film speed is plenty.
                    std::thread::sleep(Duration::from_millis(40));
                }
            }
            let _ = DestroyWindow(hwnd);
        }
        Ok(())
    }
}
