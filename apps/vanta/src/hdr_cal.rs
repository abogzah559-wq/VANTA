//! HDR calibration: the test pictures drawn in real HDR (scRGB, so brighter
//! than SDR white), and the profile that tells Windows what the screen can
//! do — its darkest black, its peak, and how saturated colours should be —
//! the way Windows' own HDR Calibration app does.

use std::sync::{Arc, Mutex};

/// What the HDR picture shows.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Picture {
    /// 0 darkest black, 1 peak in a small window, 2 peak over the whole
    /// screen, 3 colour saturation.
    pub mode: u32,
    /// The slider's light, in nits (modes 0–2).
    pub nits: f32,
    /// Colour saturation, 1 = unchanged (mode 3).
    pub saturation: f32,
}

/// A running HDR picture window: change `picture` to redraw; dropped, it
/// closes.
pub struct Window {
    pub picture: Arc<Mutex<Picture>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Window {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// Opens the HDR picture over the screen at `rect` (left, top, right,
/// bottom, desktop pixels).
pub fn open(rect: [i32; 4], first: Picture) -> Window {
    let picture = Arc::new(Mutex::new(first));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    #[cfg(windows)]
    {
        let (p, s) = (Arc::clone(&picture), Arc::clone(&stop));
        let _ = std::thread::Builder::new()
            .name("hdr-calibration".into())
            .spawn(move || {
                if let Err(e) = win::run(rect, &p, &s) {
                    if let Some(dir) = vanta_core::paths::data_dir() {
                        vanta_core::debug::append_debug_log(&dir, &format!("hdr calibration: {e}"));
                    }
                }
            });
    }
    #[cfg(not(windows))]
    let _ = rect;
    Window { picture, stop }
}

/// What an HDR profile tells Windows of a screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Its darkest black, its peak in a small window and its peak with the
    /// whole screen bright, in nits.
    pub black: f64,
    pub peak: f64,
    pub full: f64,
    /// 1 = colours as the content has them.
    pub saturation: f64,
}

/// The white of what Windows sends to a screen (D65), as XYZ.
const WHITE: [f64; 3] = [0.9505, 1.0, 1.0891];

/// The colour profile (ICC v4) with Windows' advanced-colour tag (MHC2):
/// the screen's darkest black and peak, and a saturation matrix. Windows
/// takes the whole screen's peak from the plain luminance tag.
pub fn profile(name: &str, light: &Light) -> Vec<u8> {
    fn be32(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_be_bytes());
    }
    fn s15(v: &mut Vec<u8>, x: f64) {
        v.extend_from_slice(&((x * 65536.0).round() as i32).to_be_bytes());
    }
    fn xyz(x: f64, y: f64, z: f64) -> Vec<u8> {
        let mut v = b"XYZ \0\0\0\0".to_vec();
        s15(&mut v, x);
        s15(&mut v, y);
        s15(&mut v, z);
        v
    }
    fn mluc(text: &str) -> Vec<u8> {
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let mut v = b"mluc\0\0\0\0".to_vec();
        be32(&mut v, 1);
        be32(&mut v, 12);
        v.extend_from_slice(b"enUS");
        be32(&mut v, utf16.len() as u32);
        be32(&mut v, 28);
        v.extend_from_slice(&utf16);
        v
    }
    // Linear (gamma 1) curves: scRGB is linear.
    fn curve() -> Vec<u8> {
        let mut v = b"curv\0\0\0\0".to_vec();
        be32(&mut v, 0);
        v
    }
    fn mhc2(light: &Light) -> Vec<u8> {
        let saturation = light.saturation;
        // A straight regamma LUT (2 points) for each channel.
        let entries = 2u32;
        let header = 36u32;
        let matrix_len = 12 * 4;
        let lut_len = 8 + entries * 4;
        let mut v = b"MHC2\0\0\0\0".to_vec();
        be32(&mut v, entries);
        s15(&mut v, light.black);
        s15(&mut v, light.peak);
        be32(&mut v, header);
        be32(&mut v, header + matrix_len);
        be32(&mut v, header + matrix_len + lut_len);
        be32(&mut v, header + matrix_len + 2 * lut_len);
        // Windows puts it on a colour as XYZ: each goes towards the white
        // that is as bright (Y stays, in the middle column).
        for (row, white) in WHITE.iter().enumerate() {
            for col in 0..3 {
                let own = if row == col { saturation } else { 0.0 };
                let grey = if col == 1 {
                    (1.0 - saturation) * white
                } else {
                    0.0
                };
                s15(&mut v, own + grey);
            }
            s15(&mut v, 0.0);
        }
        for _ in 0..3 {
            v.extend_from_slice(b"sf32\0\0\0\0");
            s15(&mut v, 0.0);
            s15(&mut v, 1.0);
        }
        v
    }
    let tags: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"desc", mluc(name)),
        (*b"cprt", mluc("VANTA")),
        (*b"wtpt", xyz(0.9642, 1.0, 0.8249)),
        // No screen is brighter all over than in a small window.
        (*b"lumi", xyz(0.0, light.full.min(light.peak), 0.0)),
        // BT.709 primaries, adapted to D50.
        (*b"rXYZ", xyz(0.4361, 0.2225, 0.0139)),
        (*b"gXYZ", xyz(0.3851, 0.7169, 0.0971)),
        (*b"bXYZ", xyz(0.1431, 0.0606, 0.7141)),
        (*b"rTRC", curve()),
        (*b"gTRC", curve()),
        (*b"bTRC", curve()),
        (*b"MHC2", mhc2(light)),
    ];
    let table_len = 4 + 12 * tags.len();
    let mut data = Vec::new();
    let mut table = Vec::new();
    be32(&mut table, tags.len() as u32);
    let mut offset = 128 + table_len;
    for (sig, body) in &tags {
        table.extend_from_slice(sig);
        be32(&mut table, offset as u32);
        be32(&mut table, body.len() as u32);
        let mut body = body.clone();
        while body.len() % 4 != 0 {
            body.push(0);
        }
        offset += body.len();
        data.extend_from_slice(&body);
    }
    let size = 128 + table.len() + data.len();
    let mut out = Vec::with_capacity(size);
    be32(&mut out, size as u32);
    out.extend_from_slice(b"\0\0\0\0"); // CMM
    be32(&mut out, 0x0430_0000); // version 4.3
    out.extend_from_slice(b"mntr");
    out.extend_from_slice(b"RGB ");
    out.extend_from_slice(b"XYZ ");
    out.extend_from_slice(&[0u8; 12]); // date
    out.extend_from_slice(b"acsp");
    out.extend_from_slice(b"MSFT");
    out.extend_from_slice(&[0u8; 20]); // flags, maker, model, attributes
    be32(&mut out, 0); // perceptual
    s15(&mut out, 0.9642);
    s15(&mut out, 1.0);
    s15(&mut out, 0.8249);
    out.extend_from_slice(&[0u8; 4]); // creator
    out.extend_from_slice(&[0u8; 16]); // profile id
    out.extend_from_slice(&[0u8; 28]); // reserved
    debug_assert_eq!(out.len(), 128);
    out.extend_from_slice(&table);
    out.extend_from_slice(&data);
    out
}

/// The HDR profile's file name for a screen.
pub fn profile_file(monitor_id: &str) -> String {
    let mut tag: u64 = 1469598103934665603;
    for b in monitor_id.bytes() {
        tag = (tag ^ u64::from(b)).wrapping_mul(1099511628211);
    }
    format!("VANTA HDR {:08x}.icm", tag as u32)
}

/// The HDR (advanced colour) profile Windows uses for the screen now, the
/// user's default (a file name).
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn default_profile(hdr: &crate::display_control::Hdr) -> Option<String> {
    use windows::Win32::Foundation::LUID;
    use windows::Win32::UI::ColorSystem::{
        ColorProfileGetDisplayDefault, CPST_EXTENDED_DISPLAY_COLOR_MODE, CPT_ICC,
        WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
    };
    // SAFETY: the adapter and source as Windows gave them; the name it
    // returns is freed with LocalFree once read.
    unsafe {
        let name = ColorProfileGetDisplayDefault(
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
            LUID {
                LowPart: hdr.adapter_low,
                HighPart: hdr.adapter_high,
            },
            hdr.source,
            CPT_ICC,
            CPST_EXTENDED_DISPLAY_COLOR_MODE,
        )
        .ok()?;
        let text = name.to_string().ok();
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            name.0.cast(),
        )));
        text.filter(|t| !t.is_empty())
    }
}

#[cfg(not(windows))]
pub fn default_profile(_: &crate::display_control::Hdr) -> Option<String> {
    None
}

/// Takes VANTA's HDR profile off the screen (the calibration undone).
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn forget(hdr: &crate::display_control::Hdr, monitor_id: &str) {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::LUID;
    use windows::Win32::UI::ColorSystem::{
        ColorProfileRemoveDisplayAssociation, UninstallColorProfileW,
        WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
    };
    // SAFETY: the name is alive for each call; adapter and source as Windows
    // gave them.
    unsafe {
        let _ = ColorProfileRemoveDisplayAssociation(
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
            &HSTRING::from(profile_file(monitor_id)),
            LUID {
                LowPart: hdr.adapter_low,
                HighPart: hdr.adapter_high,
            },
            hdr.source,
            true,
        );
        let _ = UninstallColorProfileW(None, &HSTRING::from(profile_file(monitor_id)), true);
    }
}

#[cfg(not(windows))]
pub fn forget(_: &crate::display_control::Hdr, _: &str) {}

/// Writes the HDR profile and makes it this screen's HDR (advanced colour)
/// profile for the user.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn keep(
    hdr: &crate::display_control::Hdr,
    monitor_id: &str,
    light: &Light,
) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::LUID;
    use windows::Win32::UI::ColorSystem::{
        ColorProfileAddDisplayAssociation, InstallColorProfileW,
        WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
    };
    let name = profile_file(monitor_id);
    let bytes = profile(name.trim_end_matches(".icm"), light);
    // Windows keeps an installed profile of the same name as it is: the one
    // from last time goes first, or games would go on getting its values.
    forget(hdr, monitor_id);
    let path = std::env::temp_dir().join(&name);
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    // SAFETY: file names alive for the calls.
    let installed = unsafe { InstallColorProfileW(None, &HSTRING::from(path.as_os_str())) };
    let _ = std::fs::remove_file(&path);
    if !installed.as_bool() {
        return Err("Windows didn't install the HDR profile".into());
    }
    // SAFETY: as above.
    unsafe {
        ColorProfileAddDisplayAssociation(
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
            &HSTRING::from(name.as_str()),
            LUID {
                LowPart: hdr.adapter_low,
                HighPart: hdr.adapter_high,
            },
            hdr.source,
            true,
            true,
        )
        .map_err(|e| format!("Windows didn't take the HDR profile ({e})"))?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn keep(_: &crate::display_control::Hdr, _: &str, _: &Light) -> Result<(), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use super::Picture;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use windows::core::{s, w, Interface, PCSTR};
    use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D::{
        ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_HARDWARE,
        D3D_FEATURE_LEVEL_11_0,
    };
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    const SHADER: &str = r#"
cbuffer P : register(b0) { float mode; float value; float peak; float sat; float aspect; float3 pad; };
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
V vs(uint id : SV_VertexID) {
    V o; float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv; o.pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1); return o;
}
float pattern(float2 p) {
    float2 g = abs(frac(p * 7.0) - 0.5);
    return (max(abs(p.x), abs(p.y)) < 0.16 && max(g.x, g.y) > 0.36) ? 1.0 : 0.0;
}
float4 ps(V i) : SV_Target {
    float2 p = (i.uv - 0.5) * float2(aspect, 1.0);
    p.y += 0.12;
    if (mode < 0.5) {
        float2 g = abs(frac(p * 6.0) - 0.5);
        float on = (max(abs(p.x), abs(p.y)) < 0.3 && max(g.x, g.y) < 0.3) ? 1.0 : 0.0;
        float v = on * value;
        return float4(v, v, v, 1);
    }
    if (mode < 1.5) {
        if (max(abs(p.x), abs(p.y)) > 0.22) return float4(0, 0, 0, 1);
        float v = lerp(value, peak, pattern(p));
        return float4(v, v, v, 1);
    }
    if (mode < 2.5) {
        float v = lerp(value, peak, pattern(p));
        return float4(v, v, v, 1);
    }
    float h = i.uv.x;
    float3 c = saturate(abs(frac(h + float3(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0);
    float l = dot(c, float3(0.2126, 0.7152, 0.0722));
    c = max(lerp(float3(l, l, l), c, sat), 0.0);
    float bright = lerp(0.3, 4.0, saturate((0.8 - i.uv.y) / 0.8));
    return float4(c * bright, 1);
}
"#;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Params {
        mode: f32,
        value: f32,
        peak: f32,
        sat: f32,
        aspect: f32,
        pad: [f32; 3],
    }

    extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            // The card above it takes the input.
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            // SAFETY: default handling.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    fn compile(entry: PCSTR, target: PCSTR) -> windows::core::Result<ID3DBlob> {
        let mut blob = None;
        // SAFETY: the source lives for the call.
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
                None,
            )?;
        }
        blob.ok_or_else(windows::core::Error::empty)
    }

    fn bytes(b: &ID3DBlob) -> &[u8] {
        // SAFETY: the blob's own pointer and size.
        unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast(), b.GetBufferSize()) }
    }

    pub fn run(
        rect: [i32; 4],
        picture: &Arc<Mutex<Picture>>,
        stop: &Arc<AtomicBool>,
    ) -> windows::core::Result<()> {
        let (w, h) = (
            (rect[2] - rect[0]).max(1) as u32,
            (rect[3] - rect[1]).max(1) as u32,
        );
        // SAFETY: plain D3D11 / DXGI / Win32 set-up; every object is owned
        // here and released when this returns.
        unsafe {
            let mut device = None;
            let mut ctx = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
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
            let inst = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: inst.into(),
                lpszClassName: w!("VantaHdrCalibration"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("VantaHdrCalibration"),
                w!("VANTA HDR calibration"),
                WS_POPUP,
                rect[0],
                rect[1],
                w as i32,
                h as i32,
                None,
                None,
                Some(inst.into()),
                None,
            )?;
            let dxgi: IDXGIDevice = device.cast()?;
            let adapter = dxgi.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                ..Default::default()
            };
            let chain = factory.CreateSwapChainForHwnd(&device, hwnd, &desc, None, None)?;
            // scRGB: linear, 1.0 = 80 nits, above 1 brighter than SDR white.
            if let Ok(c3) = chain.cast::<IDXGISwapChain3>() {
                let _ = c3.SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709);
            }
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
            let back: ID3D11Texture2D = chain.GetBuffer(0)?;
            let mut rtv = None;
            device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            let rtv = rtv.ok_or_else(windows::core::Error::empty)?;
            while !stop.load(Ordering::Acquire) {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let pic = *picture
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let params = Params {
                    mode: pic.mode as f32,
                    value: pic.nits / 80.0,
                    peak: 10_000.0 / 80.0,
                    sat: pic.saturation,
                    aspect: w as f32 / h as f32,
                    pad: [0.0; 3],
                };
                ctx.UpdateSubresource(&cb, 0, None, (&params as *const Params).cast(), 0, 0);
                ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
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
                ctx.Draw(3, 0);
                let _ = chain.Present(1, DXGI_PRESENT(0));
            }
            let _ = DestroyWindow(hwnd);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{profile, Light, WHITE};

    const LIGHT: Light = Light {
        black: 0.05,
        peak: 650.0,
        full: 300.0,
        saturation: 1.0,
    };

    /// Where the tag `sig` of profile `p` is, from its table.
    fn tag(p: &[u8], sig: &[u8; 4]) -> usize {
        let at = |i: usize| u32::from_be_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]) as usize;
        let entry = (0..at(128))
            .map(|n| 132 + n * 12)
            .find(|&e| p[e..e + 4] == sig[..])
            .unwrap();
        at(entry + 4)
    }

    /// The number (`s15Fixed16`) at `at`.
    fn number(p: &[u8], at: usize) -> f64 {
        f64::from(i32::from_be_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]])) / 65536.0
    }

    /// The full-screen brightness only drew its test picture: the profile
    /// had the small window's peak in its place.
    #[test]
    fn each_brightness_is_where_windows_reads_it() {
        let p = profile("Test", &LIGHT);
        // Y of X, Y, Z, past the type.
        let whole = tag(&p, b"lumi") + 12;
        assert_eq!(number(&p, whole), 300.0);
        let mhc2 = tag(&p, b"MHC2");
        assert!((number(&p, mhc2 + 12) - 0.05).abs() < 1e-4);
        assert_eq!(number(&p, mhc2 + 16), 650.0);
        // Never above the small window's.
        let p = profile(
            "Test",
            &Light {
                full: 900.0,
                ..LIGHT
            },
        );
        assert_eq!(number(&p, tag(&p, b"lumi") + 12), 650.0);
    }

    /// The matrix was one for red, green and blue, and Windows puts it on
    /// XYZ: any saturation but 100 % coloured the white.
    #[test]
    fn a_saturation_leaves_the_white_and_every_brightness() {
        let red = [0.4124, 0.2126, 0.0193];
        for saturation in [0.0, 0.6, 1.0, 1.3] {
            let p = profile(
                "Test",
                &Light {
                    saturation,
                    ..LIGHT
                },
            );
            let matrix = tag(&p, b"MHC2") + 36;
            let put_on = |xyz: [f64; 3]| -> [f64; 3] {
                std::array::from_fn(|row| {
                    (0..3)
                        .map(|col| number(&p, matrix + 4 * (4 * row + col)) * xyz[col])
                        .sum()
                })
            };
            let near =
                |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
            assert!(near(put_on(WHITE), WHITE), "{saturation}");
            let to = put_on(red);
            assert!((to[1] - red[1]).abs() < 1e-3, "{saturation}: {to:?}");
            if saturation == 0.0 {
                assert!(near(to, WHITE.map(|w| w * red[1])), "{to:?}");
            }
            if saturation == 1.0 {
                assert!(near(to, red), "{to:?}");
            }
        }
    }

    #[test]
    fn the_hdr_profile_is_well_formed() {
        let p = profile("Test", &LIGHT);
        assert_eq!(
            u32::from_be_bytes([p[0], p[1], p[2], p[3]]) as usize,
            p.len()
        );
        assert_eq!(&p[36..40], b"acsp");
        assert_eq!(&p[12..16], b"mntr");
        assert!(p.windows(4).any(|w| w == b"MHC2"));
        assert_eq!(p.len() % 4, 0);
    }
}
