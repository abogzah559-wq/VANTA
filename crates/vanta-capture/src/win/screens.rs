//! The screens connected, the graphics card each is on, and its light.

use super::fail;
use crate::light::Light;
use windows::core::{Interface, Result, PCWSTR};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_MODE_ROTATION_IDENTITY,
    DXGI_MODE_ROTATION_UNSPECIFIED,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutput6,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, DEVMODEW,
    ENUM_CURRENT_SETTINGS, HMONITOR, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect, IsWindow};

#[derive(Clone)]
pub struct Screen {
    /// The name Windows gives it: `\\.\DISPLAY1`.
    pub name: String,
    pub monitor: isize,
    pub rect: RECT,
    pub main: bool,
    pub adapter: IDXGIAdapter1,
    pub output: IDXGIOutput1,
    /// Says when something about the screens has changed.
    factory: IDXGIFactory1,
}

/// A screen that is in HDR now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hdr {
    /// What its pictures mean.
    pub light: Light,
    /// What a video made on it says of it.
    pub made: crate::mp4::Light,
}

impl Screen {
    /// False once a screen was connected, taken away or set otherwise since
    /// this was asked for: HDR turned on or off among it.
    pub fn is_current(&self) -> bool {
        // SAFETY: a live factory.
        unsafe { self.factory.IsCurrent() }.as_bool()
    }

    /// `None` for one that is not in HDR.
    pub fn hdr(&self) -> Option<Hdr> {
        // SAFETY: a plain question to a live output.
        let desc = unsafe { self.output.cast::<IDXGIOutput6>().ok()?.GetDesc1() }.ok()?;
        if desc.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
            return None;
        }
        let white = white_of(&self.name).unwrap_or_default();
        let light = Light::hdr(white, f64::from(desc.MaxLuminance));
        let at = |p: [f32; 2]| (p[0], p[1]);
        Some(Hdr {
            light,
            made: crate::mp4::Light {
                primaries: [
                    at(desc.RedPrimary),
                    at(desc.GreenPrimary),
                    at(desc.BluePrimary),
                    at(desc.WhitePoint),
                ],
                least: desc.MinLuminance.clamp(0.0, 10.0),
                most: light.peak as f32,
                whole: desc.MaxFullFrameLuminance.clamp(0.0, light.peak as f32),
            },
        })
    }

    /// Whether it stands on its side or on its head: the older way hands
    /// its pictures over as if it did not.
    pub fn is_turned(&self) -> bool {
        // SAFETY: a plain question to a live output.
        let desc = unsafe { self.output.GetDesc() };
        desc.is_ok_and(|d| {
            d.Rotation != DXGI_MODE_ROTATION_IDENTITY
                && d.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED
        })
    }

    /// What Windows calls its graphics card.
    pub fn card(&self) -> Option<String> {
        // SAFETY: a plain question to a live adapter.
        let desc = unsafe { self.adapter.GetDesc() }.ok()?;
        Some(text(&desc.Description))
    }

    /// Whether it is still connected.
    pub fn is_there(&self) -> bool {
        all().is_ok_and(|all| all.iter().any(|s| s.name == self.name))
    }

    /// How it is set now.
    fn mode(&self) -> Option<DEVMODEW> {
        let name: Vec<u16> = self.name.encode_utf16().chain(Some(0)).collect();
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: a name with its end, a sized structure.
        let ok = unsafe {
            EnumDisplaySettingsW(PCWSTR(name.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode)
        };
        ok.as_bool().then_some(mode)
    }

    /// How many pictures a second it shows.
    pub fn refresh(&self) -> u32 {
        match self.mode().map(|m| m.dmDisplayFrequency) {
            Some(n) if n > 1 => whole_rate(n),
            _ => 60,
        }
    }

    /// Its graphics card, ready to capture and encode; Windows' own
    /// renderer where there is none that can (Windows' basic display driver,
    /// a virtual PC), which captures too.
    pub fn device(&self) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
        let card = Some(&self.adapter);
        let video = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        made(card, video)
            .or_else(|e| made(card, D3D11_CREATE_DEVICE_BGRA_SUPPORT).map_err(|_| e))
            .or_else(|e| made(None, D3D11_CREATE_DEVICE_BGRA_SUPPORT).map_err(|_| e))
    }

    pub fn size(&self) -> (u32, u32) {
        (
            (self.rect.right - self.rect.left).max(1) as u32,
            (self.rect.bottom - self.rect.top).max(1) as u32,
        )
    }
}

/// A device of this graphics card, or of Windows' own renderer.
fn made(
    card: Option<&IDXGIAdapter1>,
    flags: D3D11_CREATE_DEVICE_FLAG,
) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let adapter = card.map(|c| c.cast::<IDXGIAdapter>()).transpose()?;
    let kind = match adapter {
        Some(_) => D3D_DRIVER_TYPE_UNKNOWN,
        None => D3D_DRIVER_TYPE_WARP,
    };
    let (mut device, mut ctx) = (None, None);
    // SAFETY: a plain set-up call with valid out pointers.
    unsafe {
        D3D11CreateDevice(
            adapter.as_ref(),
            kind,
            HMODULE::default(),
            flags,
            Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )?;
    }
    let device = device.ok_or_else(|| fail("no device"))?;
    let ctx = ctx.ok_or_else(|| fail("no context"))?;
    // The encoder uses the device from its own threads.
    // SAFETY: a live device.
    let _ = unsafe {
        device
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true)
    };
    Ok((device, ctx))
}

/// Windows leaves out the part after the point: 59.94 is told as 59, and is
/// 60 for a video.
fn whole_rate(told: u32) -> u32 {
    if [24, 30, 60, 120, 144, 165, 240].contains(&(told + 1)) {
        told + 1
    } else {
        told
    }
}

/// White of the ordinary windows on an HDR screen, nits.
fn white_of(screen: &str) -> Option<f64> {
    let (mut np, mut nm) = (0u32, 0u32);
    // SAFETY: sizes for the query below, then buffers of those sizes; each
    // question names its own structure and size.
    unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm)
            .ok()
            .ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        )
        .ok()
        .ok()?;
        for p in paths.iter().take(np as usize) {
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: p.sourceInfo.adapterId,
                    id: p.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut name.header) != 0
                || !text(&name.viewGdiDeviceName).eq_ignore_ascii_case(screen)
            {
                continue;
            }
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                    size: size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                    adapterId: p.targetInfo.adapterId,
                    id: p.targetInfo.id,
                },
                ..Default::default()
            };
            return (DisplayConfigGetDeviceInfo(&mut white.header) == 0)
                .then(|| f64::from(white.SDRWhiteLevel) / 1000.0 * crate::light::UNIT);
        }
    }
    None
}

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

/// Places and sizes in true pixels on this thread while it lives. A thread
/// of a program that did not ask for them is told a scaled screen's as if
/// it were smaller.
struct TruePixels(DPI_AWARENESS_CONTEXT);

impl TruePixels {
    fn new() -> Self {
        // SAFETY: this thread's own setting.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for TruePixels {
    fn drop(&mut self) {
        // SAFETY: what this thread had before.
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

/// Every screen that shows the desktop, the main one first.
pub fn all() -> Result<Vec<Screen>> {
    let _true = TruePixels::new();
    let mut found = Vec::new();
    // SAFETY: plain DXGI enumeration; every object is owned here.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut a = 0;
        while let Ok(adapter) = factory.EnumAdapters1(a) {
            a += 1;
            let mut o = 0;
            while let Ok(output) = adapter.EnumOutputs(o) {
                o += 1;
                let desc = output.GetDesc()?;
                if !desc.AttachedToDesktop.as_bool() {
                    continue;
                }
                let rect = desc.DesktopCoordinates;
                found.push(Screen {
                    name: text(&desc.DeviceName),
                    monitor: desc.Monitor.0 as isize,
                    rect,
                    main: rect.left == 0 && rect.top == 0,
                    adapter: adapter.clone(),
                    output: output.cast()?,
                    factory: factory.clone(),
                });
            }
        }
    }
    found.sort_by_key(|s| !s.main);
    if found.is_empty() {
        return Err(fail("no screen to capture"));
    }
    Ok(found)
}

/// The screen with this name; the main one for an empty name or for a
/// screen that is not connected.
pub fn named(name: &str) -> Result<Screen> {
    let mut all = all()?;
    let i = all
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(name))
        .unwrap_or(0);
    Ok(all.swap_remove(i))
}

/// The screen most of a window is on.
pub fn of_window(handle: isize) -> Result<Screen> {
    named(&name_of(HMONITOR(monitor_of(handle) as *mut _)).unwrap_or_default())
}

/// The same, by its number alone.
pub fn monitor_of(handle: isize) -> isize {
    // SAFETY: any value may be asked about.
    unsafe { MonitorFromWindow(HWND(handle as *mut _), MONITOR_DEFAULTTOPRIMARY) }.0 as isize
}

/// The name of the screen the pointer is on.
pub fn under_the_pointer() -> String {
    let mut p = POINT::default();
    // SAFETY: a valid out pointer; any point may be asked about.
    let m = unsafe {
        let _ = GetCursorPos(&mut p);
        MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)
    };
    name_of(m).unwrap_or_default()
}

/// Whether there is such a window.
pub fn is_there(handle: isize) -> bool {
    // SAFETY: any value may be asked about.
    unsafe { IsWindow(Some(HWND(handle as *mut _))) }.as_bool()
}

/// Whether the window covers its whole screen.
pub fn fills(handle: isize, screen: &Screen) -> bool {
    let mut r = RECT::default();
    // SAFETY: a valid out pointer; a stale window is refused.
    unsafe { GetWindowRect(HWND(handle as *mut _), &mut r) }.is_ok()
        && r.left <= screen.rect.left
        && r.top <= screen.rect.top
        && r.right >= screen.rect.right
        && r.bottom >= screen.rect.bottom
}

/// The size of a window as it is seen.
pub fn window_size(handle: isize) -> Option<(u32, u32)> {
    let mut r = RECT::default();
    // SAFETY: a valid out pointer of the size given; a stale window is
    // refused.
    unsafe {
        DwmGetWindowAttribute(
            HWND(handle as *mut _),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::from_mut(&mut r).cast(),
            size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

fn name_of(monitor: HMONITOR) -> Option<String> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: a sized structure; a stale handle is refused.
    unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }
        .as_bool()
        .then(|| text(&info.szDevice))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_UNAWARE;

    /// A PC without a graphics card Windows can use captures too.
    #[test]
    fn windows_own_renderer_takes_the_cards_place() {
        let (device, _) = made(None, D3D11_CREATE_DEVICE_BGRA_SUPPORT).unwrap();
        // SAFETY: a plain question to a live device.
        let level = unsafe { device.GetFeatureLevel() };
        assert!(level.0 >= D3D_FEATURE_LEVEL_11_0.0);
    }

    /// The app asks on a thread of its own, which Windows tells a scaled
    /// screen's size as if it were smaller.
    #[test]
    fn a_screens_size_is_in_its_own_pixels_on_any_thread() {
        // SAFETY: this thread's own setting, put back below.
        let was = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE) };
        let Ok(all) = all() else { return };
        for s in &all {
            let Some(mode) = s.mode() else { continue };
            assert_eq!(
                s.size(),
                (mode.dmPelsWidth, mode.dmPelsHeight),
                "{}",
                s.name
            );
        }
        // The thread is as it was.
        // SAFETY: as above.
        let now = unsafe { SetThreadDpiAwarenessContext(was) };
        // SAFETY: two plain values.
        let same = unsafe {
            windows::Win32::UI::HiDpi::AreDpiAwarenessContextsEqual(
                now,
                DPI_AWARENESS_CONTEXT_UNAWARE,
            )
        };
        assert!(same.as_bool());
    }
}
