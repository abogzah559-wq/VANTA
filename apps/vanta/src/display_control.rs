//! Each screen's light and colour, set by VANTA and kept by Windows.
//!
//! - Brightness and contrast go to the screen itself over DDC/CI: the
//!   screen keeps them, with or without VANTA.
//! - The colour (red, green, blue, gamma, black level) is a calibration
//!   curve: VANTA applies it at once and writes it into a colour profile
//!   (ICC with a `vcgt` curve) that Windows loads by itself at every
//!   sign-in, so it stays after VANTA is closed or removed.
//! - HDR is Windows' own switch per screen.
//!
//! Everything here is plain Win32; nothing else is needed.

#![allow(unsafe_code)]

use serde::{Deserialize, Serialize};

/// One screen's colour adjustment. Neutral values change nothing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ColorAdjust {
    /// 0.5 … 1.5 each: how much of red, green and blue.
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    /// 0.6 … 1.6: above 1 lifts the middle tones, below 1 deepens them.
    pub gamma: f32,
    /// −0.2 … 0.2: lifts or lowers the darkest shades.
    pub black: f32,
}

impl Default for ColorAdjust {
    fn default() -> Self {
        Self {
            red: 1.0,
            green: 1.0,
            blue: 1.0,
            gamma: 1.0,
            black: 0.0,
        }
    }
}

impl ColorAdjust {
    pub fn is_neutral(&self) -> bool {
        let d = Self::default();
        let near = |a: f32, b: f32| (a - b).abs() < 0.004;
        near(self.red, d.red)
            && near(self.green, d.green)
            && near(self.blue, d.blue)
            && near(self.gamma, d.gamma)
            && near(self.black, d.black)
    }

    /// The 3 × 256 curve Windows loads into the graphics card for this
    /// screen.
    pub fn ramp(&self) -> [[u16; 256]; 3] {
        let gains = [self.red, self.green, self.blue];
        let gamma = self.gamma.clamp(0.6, 1.6);
        let black = self.black.clamp(-0.2, 0.2);
        let mut out = [[0u16; 256]; 3];
        for (c, gain) in gains.iter().enumerate() {
            let gain = gain.clamp(0.5, 1.5);
            for (i, v) in out[c].iter_mut().enumerate() {
                let x = i as f32 / 255.0;
                // Gamma bends the middle, black moves the bottom (fading to
                // nothing at white), the gain scales the channel.
                let mut y = x.powf(1.0 / gamma);
                y += black * (1.0 - x);
                y *= gain;
                *v = (y.clamp(0.0, 1.0) * 65535.0).round() as u16;
            }
        }
        // Windows refuses a curve that isn't rising: keep it monotonic.
        for ch in &mut out {
            for i in 1..256 {
                if ch[i] < ch[i - 1] {
                    ch[i] = ch[i - 1];
                }
            }
        }
        out
    }
}

/// A colour profile (ICC v2, display class, sRGB primaries) carrying
/// `ramp` as its calibration curve: what Windows' calibration loader puts
/// back on the screen at every sign-in.
pub fn icc_with_curve(name: &str, ramp: &[[u16; 256]; 3]) -> Vec<u8> {
    fn be32(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_be_bytes());
    }
    fn fixed(v: &mut Vec<u8>, x: f64) {
        be32(v, (x * 65536.0).round() as i32 as u32);
    }
    fn xyz(x: f64, y: f64, z: f64) -> Vec<u8> {
        let mut v = b"XYZ \0\0\0\0".to_vec();
        fixed(&mut v, x);
        fixed(&mut v, y);
        fixed(&mut v, z);
        v
    }
    let mut desc = b"desc\0\0\0\0".to_vec();
    let ascii: Vec<u8> = name.bytes().filter(u8::is_ascii).chain(Some(0)).collect();
    be32(&mut desc, ascii.len() as u32);
    desc.extend_from_slice(&ascii);
    // No Unicode or ScriptCode descriptions.
    desc.extend_from_slice(&[0; 8]);
    desc.extend_from_slice(&[0; 3]);
    desc.extend_from_slice(&[0; 67]);
    let mut cprt = b"text\0\0\0\0".to_vec();
    cprt.extend_from_slice(b"Made with VANTA\0");
    let mut curv = b"curv\0\0\0\0".to_vec();
    be32(&mut curv, 1);
    // Gamma 2.2 as u8Fixed8.
    curv.extend_from_slice(&0x0233u16.to_be_bytes());
    let mut vcgt = b"vcgt\0\0\0\0".to_vec();
    be32(&mut vcgt, 0); // a table
    vcgt.extend_from_slice(&3u16.to_be_bytes());
    vcgt.extend_from_slice(&256u16.to_be_bytes());
    vcgt.extend_from_slice(&2u16.to_be_bytes());
    for ch in ramp {
        for v in ch {
            vcgt.extend_from_slice(&v.to_be_bytes());
        }
    }
    let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"desc", desc),
        (b"cprt", cprt),
        (b"wtpt", xyz(0.9642, 1.0, 0.8249)),
        (b"rXYZ", xyz(0.4361, 0.2225, 0.0139)),
        (b"gXYZ", xyz(0.3851, 0.7169, 0.0971)),
        (b"bXYZ", xyz(0.1431, 0.0606, 0.7141)),
        (b"rTRC", curv.clone()),
        (b"gTRC", curv.clone()),
        (b"bTRC", curv),
        (b"vcgt", vcgt),
    ];
    let table_len = 4 + 12 * tags.len();
    let mut offset = 128 + table_len;
    let mut table = Vec::new();
    be32(&mut table, tags.len() as u32);
    let mut data = Vec::new();
    for (sig, body) in &tags {
        while !offset.is_multiple_of(4) {
            offset += 1;
            data.push(0);
        }
        table.extend_from_slice(*sig);
        be32(&mut table, offset as u32);
        be32(&mut table, body.len() as u32);
        data.extend_from_slice(body);
        offset += body.len();
    }
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
    let size = 128 + table.len() + data.len();
    let mut out = Vec::with_capacity(size);
    be32(&mut out, size as u32);
    be32(&mut out, 0);
    be32(&mut out, 0x0210_0000);
    out.extend_from_slice(b"mntrRGB XYZ ");
    // Date: a fixed day (the profile's content, not its age, matters).
    for x in [2026u16, 1, 1, 0, 0, 0] {
        out.extend_from_slice(&x.to_be_bytes());
    }
    out.extend_from_slice(b"acspMSFT");
    out.extend_from_slice(&[0; 24]); // flags, maker, model, attributes
    be32(&mut out, 0); // perceptual
    fixed(&mut out, 0.9642);
    fixed(&mut out, 1.0);
    fixed(&mut out, 0.8249);
    out.resize(128, 0);
    out.extend_from_slice(&table);
    out.extend_from_slice(&data);
    out
}

/// One screen as Windows knows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    /// The GDI name, `\\.\DISPLAY1`.
    pub device: String,
    /// The monitor's device ID (`MONITOR\…\{…}\0001`), what colour
    /// profiles are tied to.
    pub monitor_id: String,
    /// Its device path (`\\?\DISPLAY#…`), its own wherever it is plugged
    /// in; empty when Windows gives none.
    pub path: String,
    /// Windows' number for it, as Settings > Display shows it.
    pub number: u32,
    /// The name the screen gives itself.
    pub name: String,
    /// It is part of the PC: it gives itself no name then.
    pub built_in: bool,
    pub primary: bool,
    /// Left, top, right, bottom in desktop pixels.
    pub rect: [i32; 4],
    pub hmonitor: isize,
    /// Brightness and contrast over DDC/CI: (min, now, max); `None` when
    /// the screen doesn't answer.
    pub brightness: Option<(u32, u32, u32)>,
    pub contrast: Option<(u32, u32, u32)>,
    pub hdr: Option<Hdr>,
}

/// HDR on one screen: whether it can, whether it is on, and where to send
/// the switch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hdr {
    pub supported: bool,
    pub on: bool,
    pub adapter_low: u32,
    pub adapter_high: i32,
    pub target: u32,
    /// The desktop source this screen shows (what HDR profiles are tied
    /// to, with the adapter).
    pub source: u32,
}

/// A screen Windows knows on an output: it keeps those that were there
/// before, and does not say which comes first.
#[derive(Debug, Clone, Default)]
struct Known {
    /// Its device ID (`MONITOR\…`).
    id: String,
    /// Its device interface (`\\?\DISPLAY#…`).
    interface: String,
    /// It shows the desktop.
    active: bool,
}

/// The device ID of the screen an output shows now: the one with the
/// device interface `shown`, or the first that shows the desktop. A colour
/// profile tied to another one's goes to another screen.
fn shown_now(known: &[Known], shown: Option<&str>) -> Option<String> {
    let shown = shown.filter(|s| !s.is_empty());
    shown
        .and_then(|s| known.iter().find(|k| k.interface.eq_ignore_ascii_case(s)))
        .or_else(|| known.iter().find(|k| k.active))
        .or_else(|| known.first())
        .map(|k| k.id.clone())
}

#[cfg(windows)]
mod win {
    use super::{Hdr, Monitor};
    use std::mem::size_of;
    use windows::core::{BOOL, PCWSTR};
    use windows::Win32::Devices::Display::{
        DestroyPhysicalMonitors, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
        GetMonitorBrightness, GetMonitorContrast, GetNumberOfPhysicalMonitorsFromHMONITOR,
        GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, QueryDisplayConfig,
        SetMonitorBrightness, SetMonitorContrast, SetVCPFeature,
        DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO,
        DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, PHYSICAL_MONITOR,
        QDC_ONLY_ACTIVE_PATHS,
    };
    use windows::Win32::Foundation::{HANDLE, LPARAM, LUID, RECT};
    use windows::Win32::Graphics::Gdi::{
        CreateDCW, DeleteDC, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW,
        DISPLAY_DEVICEW, HDC, HMONITOR, MONITORINFOEXW,
    };
    use windows::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};
    use windows::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn from_wide(w: &[u16]) -> String {
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    }

    /// An active display path: what shows a desktop on a screen.
    struct Shown {
        /// The GDI name.
        device: String,
        /// The name the screen gives itself.
        name: String,
        /// The screen's device interface (`\\?\DISPLAY#…`).
        interface: String,
        built_in: bool,
        adapter: LUID,
        target: u32,
        source: u32,
    }

    /// Every active display path.
    fn paths() -> Vec<Shown> {
        let mut out = Vec::new();
        let (mut np, mut nm) = (0u32, 0u32);
        // SAFETY: sizes for the query below.
        if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) }.is_err()
        {
            return out;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        // SAFETY: buffers of the sizes just returned.
        if unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut np,
                paths.as_mut_ptr(),
                &mut nm,
                modes.as_mut_ptr(),
                None,
            )
        }
        .is_err()
        {
            return out;
        }
        for p in paths.iter().take(np as usize) {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: p.sourceInfo.adapterId,
                    id: p.sourceInfo.id,
                },
                ..Default::default()
            };
            let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: p.targetInfo.adapterId,
                    id: p.targetInfo.id,
                },
                ..Default::default()
            };
            // SAFETY: each header names its own struct and size.
            unsafe {
                if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                    continue;
                }
                let _ = DisplayConfigGetDeviceInfo(&mut tgt.header);
            }
            out.push(Shown {
                device: from_wide(&src.viewGdiDeviceName),
                name: from_wide(&tgt.monitorFriendlyDeviceName),
                interface: from_wide(&tgt.monitorDevicePath),
                built_in: [
                    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
                    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
                    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
                    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
                ]
                .contains(&tgt.outputTechnology),
                adapter: p.targetInfo.adapterId,
                target: p.targetInfo.id,
                source: p.sourceInfo.id,
            });
        }
        out
    }

    fn hdr_of(adapter: LUID, target: u32, source: u32) -> Option<Hdr> {
        let mut info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                size: size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
                adapterId: adapter,
                id: target,
            },
            ..Default::default()
        };
        // SAFETY: the header names its own struct and size.
        if unsafe { DisplayConfigGetDeviceInfo(&mut info.header) } != 0 {
            return None;
        }
        // SAFETY: the union's plain bit field view.
        let bits = unsafe { info.Anonymous.value };
        Some(Hdr {
            supported: bits & 1 != 0,
            // Windows 11 says "on" for a normal screen whose colours it
            // manages, too: bit 2 tells that one apart.
            on: bits & 2 != 0 && bits & 4 == 0,
            adapter_low: adapter.LowPart,
            adapter_high: adapter.HighPart,
            target,
            source,
        })
    }

    /// Runs `f` with the screen's DDC/CI handle (the first physical
    /// monitor behind it).
    fn with_physical<T>(hmon: isize, f: impl FnOnce(HANDLE) -> T) -> Option<T> {
        let hmon = HMONITOR(hmon as *mut _);
        let mut n = 0u32;
        // SAFETY: a monitor handle from EnumDisplayMonitors.
        unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut n) }.ok()?;
        if n == 0 {
            return None;
        }
        let mut list = vec![PHYSICAL_MONITOR::default(); n as usize];
        // SAFETY: a buffer of the count just returned.
        unsafe { GetPhysicalMonitorsFromHMONITOR(hmon, &mut list) }.ok()?;
        let r = f(list[0].hPhysicalMonitor);
        // SAFETY: the handles just opened.
        let _ = unsafe { DestroyPhysicalMonitors(&list) };
        Some(r)
    }

    /// A DDC/CI value: minimum, now, maximum.
    type Range = Option<(u32, u32, u32)>;

    fn read_ddc(hmon: isize) -> (Range, Range) {
        with_physical(hmon, |h| {
            let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
            // SAFETY: a physical monitor handle; plain out values.
            let br = (unsafe { GetMonitorBrightness(h, &mut a, &mut b, &mut c) } != 0)
                .then_some((a, b, c));
            let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
            // SAFETY: as above.
            let ct = (unsafe { GetMonitorContrast(h, &mut a, &mut b, &mut c) } != 0)
                .then_some((a, b, c));
            (br, ct)
        })
        .unwrap_or((None, None))
    }

    /// The screen's brightness and contrast as it reports them now.
    pub fn levels(hmon: isize) -> (Range, Range) {
        read_ddc(hmon)
    }

    /// VCP code 0x87, sharpness: (0, now, highest), when the screen has it.
    const SHARPNESS: u8 = 0x87;

    pub fn sharpness(hmon: isize) -> Range {
        with_physical(hmon, |h| {
            let (mut now, mut high) = (0u32, 0u32);
            // SAFETY: a physical monitor handle; plain out values.
            (unsafe {
                GetVCPFeatureAndVCPFeatureReply(h, SHARPNESS, None, &mut now, Some(&mut high))
            } != 0)
                .then_some((0, now, high))
        })
        .flatten()
    }

    pub fn set_sharpness(hmon: isize, v: u32) -> bool {
        // SAFETY: a physical monitor handle.
        with_physical(hmon, |h| unsafe { SetVCPFeature(h, SHARPNESS, v) } != 0).unwrap_or(false)
    }

    pub fn set_brightness(hmon: isize, v: u32) -> bool {
        // SAFETY: a physical monitor handle.
        with_physical(hmon, |h| unsafe { SetMonitorBrightness(h, v) } != 0).unwrap_or(false)
    }

    pub fn set_contrast(hmon: isize, v: u32) -> bool {
        // SAFETY: a physical monitor handle.
        with_physical(hmon, |h| unsafe { SetMonitorContrast(h, v) } != 0).unwrap_or(false)
    }

    /// The screens Windows knows on the output `device`, those it showed
    /// before too: the most asked for.
    const ON_AN_OUTPUT: u32 = 32;

    /// The device ID of the screen `device` shows now, `interface` its
    /// device interface when known.
    fn monitor_id(device: &str, interface: Option<&str>) -> String {
        let name = wide(device);
        let ask = |n: u32, flags: u32| {
            let mut dd = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // SAFETY: the adapter's GDI name; the struct sized above.
            unsafe { EnumDisplayDevicesW(PCWSTR(name.as_ptr()), n, &mut dd, flags) }
                .as_bool()
                .then_some(dd)
        };
        let known: Vec<super::Known> = (0..ON_AN_OUTPUT)
            .map_while(|n| {
                let by_id = ask(n, 0)?;
                Some(super::Known {
                    id: from_wide(&by_id.DeviceID),
                    interface: ask(n, EDD_GET_DEVICE_INTERFACE_NAME)
                        .map(|dd| from_wide(&dd.DeviceID))
                        .unwrap_or_default(),
                    active: by_id.StateFlags.0 & ACTIVE != 0,
                })
            })
            .collect();
        super::shown_now(&known, interface).unwrap_or_default()
    }

    /// `DISPLAY_DEVICE_ACTIVE`: the screen shows the desktop.
    const ACTIVE: u32 = 1;

    /// A monitor as enumerated: handle, GDI name, rectangle, primary.
    type Found = (isize, String, [i32; 4], bool);

    /// Every screen, with what it can do. Asking each screen over DDC/CI
    /// takes a moment: call it off the UI thread.
    pub fn monitors() -> Vec<Monitor> {
        let mut all = places();
        for m in &mut all {
            (m.brightness, m.contrast) = read_ddc(m.hmonitor);
        }
        all
    }

    /// Every screen and where it is, without asking it anything: its
    /// brightness and contrast are left out.
    pub fn places() -> Vec<Monitor> {
        unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
            // SAFETY: `lp` is the Vec passed below, alive for the enumeration.
            let list = unsafe { &mut *(lp.0 as *mut Vec<Found>) };
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            // SAFETY: a monitor handle from the enumeration; the struct sized.
            if unsafe { GetMonitorInfoW(h, &mut info.monitorInfo) }.as_bool() {
                let r = info.monitorInfo.rcMonitor;
                list.push((
                    h.0 as isize,
                    from_wide(&info.szDevice),
                    [r.left, r.top, r.right, r.bottom],
                    info.monitorInfo.dwFlags & 1 != 0,
                ));
            }
            true.into()
        }
        let mut found: Vec<Found> = Vec::new();
        // SAFETY: the callback only touches `found`, alive for the call.
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(each),
                LPARAM(&mut found as *mut _ as isize),
            );
        }
        let paths = paths();
        let mut out = Vec::new();
        for (hmon, device, rect, primary) in found {
            let path = paths
                .iter()
                .find(|p| p.device.eq_ignore_ascii_case(&device));
            let name = path
                .map(|p| p.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| device.trim_start_matches(r"\\.\").to_owned());
            let hdr = path.and_then(|p| hdr_of(p.adapter, p.target, p.source));
            out.push(Monitor {
                monitor_id: monitor_id(&device, path.map(|p| p.interface.as_str())),
                path: path.map(|p| p.interface.clone()).unwrap_or_default(),
                number: number_of(&device),
                built_in: path.is_some_and(|p| p.built_in),
                device,
                name,
                primary,
                rect,
                hmonitor: hmon,
                brightness: None,
                contrast: None,
                hdr,
            });
        }
        out.sort_by_key(|m| (!m.primary, m.number));
        out
    }

    /// Windows' number for the screen on `device`: the one in that name.
    fn number_of(device: &str) -> u32 {
        let digits = device.trim_start_matches(|c: char| !c.is_ascii_digit());
        digits.parse().unwrap_or(0)
    }

    /// Puts `ramp` on the screen now.
    pub fn apply_ramp(device: &str, ramp: &[[u16; 256]; 3]) -> bool {
        let name = wide(device);
        // SAFETY: a DC for this screen only, deleted below; the ramp is the
        // 3 × 256 u16 layout the call takes.
        unsafe {
            let dc = CreateDCW(
                PCWSTR(windows::core::w!("DISPLAY").as_ptr()),
                PCWSTR(name.as_ptr()),
                None,
                None,
            );
            if dc.is_invalid() {
                return false;
            }
            let ok = SetDeviceGammaRamp(dc, ramp.as_ptr().cast()).as_bool();
            let _ = DeleteDC(dc);
            ok
        }
    }

    /// The curve on the screen now, as the graphics driver reports it.
    pub fn read_ramp(device: &str) -> Option<[[u16; 256]; 3]> {
        let name = wide(device);
        let mut ramp = [[0u16; 256]; 3];
        // SAFETY: as in `apply_ramp`; the ramp is written in place.
        unsafe {
            let dc = CreateDCW(
                PCWSTR(windows::core::w!("DISPLAY").as_ptr()),
                PCWSTR(name.as_ptr()),
                None,
                None,
            );
            if dc.is_invalid() {
                return None;
            }
            let ok = GetDeviceGammaRamp(dc, ramp.as_mut_ptr().cast()).as_bool();
            let _ = DeleteDC(dc);
            ok.then_some(ramp)
        }
    }

    /// The colour profile Windows uses for the screen now, the user's
    /// default (a file name).
    pub fn default_profile(monitor_id: &str) -> Option<String> {
        use windows::Win32::UI::ColorSystem::{
            WcsGetDefaultColorProfile, WcsGetDefaultColorProfileSize, CPST_NONE, CPT_ICC,
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
        };
        let dev = wide(monitor_id);
        let mut size = 0u32;
        // SAFETY: NUL-terminated strings alive for each call; the buffer is
        // the size Windows gave, in bytes.
        unsafe {
            if !WcsGetDefaultColorProfileSize(
                WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                PCWSTR(dev.as_ptr()),
                CPT_ICC,
                CPST_NONE,
                0,
                &mut size,
            )
            .as_bool()
                || size < 2
            {
                return None;
            }
            let mut buf = vec![0u16; size as usize / 2];
            if !WcsGetDefaultColorProfile(
                WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                PCWSTR(dev.as_ptr()),
                CPT_ICC,
                CPST_NONE,
                0,
                size,
                windows::core::PWSTR(buf.as_mut_ptr()),
            )
            .as_bool()
            {
                return None;
            }
            Some(from_wide(&buf)).filter(|n| !n.is_empty())
        }
    }
}

/// The monitor device class, 'mntr'.
#[cfg(windows)]
const CLASS_MONITOR: u32 = 0x6D6E_7472;

/// Whether Windows goes by the user's own colour profiles for the screen
/// (else by the PC's), and whether it puts profiles' curves on at sign-in.
/// None where it does not say.
#[cfg(windows)]
pub fn uses(monitor_id: &str) -> (Option<bool>, Option<bool>) {
    use windows::core::{BOOL, HSTRING};
    use windows::Win32::UI::ColorSystem::{
        WcsGetCalibrationManagementState, WcsGetUsePerUserProfiles,
    };
    let (mut own, mut managed) = (BOOL(0), BOOL(0));
    // SAFETY: the name is alive for the call; two live out values.
    unsafe {
        let said = WcsGetUsePerUserProfiles(&HSTRING::from(monitor_id), CLASS_MONITOR, &mut own);
        let own = said.as_bool().then_some(own.as_bool());
        let said = WcsGetCalibrationManagementState(&mut managed);
        (own, said.as_bool().then_some(managed.as_bool()))
    }
}

/// Gives back what [`uses`] said before [`keep`] changed it (none: it stays).
#[cfg(windows)]
pub fn use_again(monitor_id: &str, own: Option<bool>, managed: Option<bool>) {
    use windows::core::HSTRING;
    use windows::Win32::UI::ColorSystem::{
        WcsSetCalibrationManagementState, WcsSetUsePerUserProfiles,
    };
    // SAFETY: the name is alive for the call.
    unsafe {
        if let Some(own) = own {
            let _ = WcsSetUsePerUserProfiles(&HSTRING::from(monitor_id), CLASS_MONITOR, own);
        }
        if let Some(managed) = managed {
            let _ = WcsSetCalibrationManagementState(managed);
        }
    }
}

#[cfg(windows)]
pub use win::{
    apply_ramp, default_profile, levels, monitors, places, read_ramp, set_brightness, set_contrast,
    set_sharpness, sharpness,
};

/// The profile file VANTA writes for a screen.
pub fn profile_name(monitor_id: &str) -> String {
    let mut h: u32 = 2166136261;
    for b in monitor_id.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(16777619);
    }
    format!("VANTA-{h:08x}.icm")
}

/// Makes the colour stay: writes the profile, installs it and makes it this
/// screen's default, with Windows loading its curve at every sign-in. A
/// neutral adjustment removes VANTA's profile instead.
#[cfg(windows)]
pub fn keep(monitor_id: &str, adjust: &ColorAdjust) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::ColorSystem::{
        InstallColorProfileW, WcsAssociateColorProfileWithDevice, WcsSetCalibrationManagementState,
        WcsSetDefaultColorProfile, WcsSetUsePerUserProfiles, CPST_NONE, CPT_ICC,
        WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
    };
    if monitor_id.is_empty() {
        return Err("this screen has no device ID".into());
    }
    if adjust.is_neutral() {
        forget(monitor_id);
        return Ok(());
    }
    // Windows keeps an installed profile of the same name as it is, so the
    // one from last time goes first; otherwise its old curve comes back a
    // moment later.
    forget(monitor_id);
    let name = profile_name(monitor_id);
    let tmp = std::env::temp_dir().join(&name);
    std::fs::write(&tmp, icc_with_curve("VANTA screen colour", &adjust.ramp()))
        .map_err(|e| e.to_string())?;
    let w = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let path = w(&tmp.to_string_lossy());
    let pname = w(&name);
    let dev = w(monitor_id);
    // SAFETY: NUL-terminated strings alive for each call.
    unsafe {
        if !InstallColorProfileW(PCWSTR::null(), PCWSTR(path.as_ptr())).as_bool() {
            return Err("Windows didn't install the colour profile".into());
        }
        let _ = WcsSetUsePerUserProfiles(PCWSTR(dev.as_ptr()), CLASS_MONITOR, true);
        let _ = WcsAssociateColorProfileWithDevice(
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
            PCWSTR(pname.as_ptr()),
            PCWSTR(dev.as_ptr()),
        );
        if !WcsSetDefaultColorProfile(
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
            PCWSTR(dev.as_ptr()),
            CPT_ICC,
            CPST_NONE,
            0,
            PCWSTR(pname.as_ptr()),
        )
        .as_bool()
        {
            return Err("Windows didn't make it the screen's profile".into());
        }
        // "Use Windows display calibration": the loader applies the curve.
        let _ = WcsSetCalibrationManagementState(true);
    }
    let _ = std::fs::remove_file(tmp);
    Ok(())
}

/// Removes VANTA's colour profile from a screen.
#[cfg(windows)]
pub fn forget(monitor_id: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::ColorSystem::{
        UninstallColorProfileW, WcsDisassociateColorProfileFromDevice,
        WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
    };
    let w = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let pname = w(&profile_name(monitor_id));
    let dev = w(monitor_id);
    // SAFETY: NUL-terminated strings alive for each call.
    unsafe {
        let _ = WcsDisassociateColorProfileFromDevice(
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
            PCWSTR(pname.as_ptr()),
            PCWSTR(dev.as_ptr()),
        );
        let _ = UninstallColorProfileW(PCWSTR::null(), PCWSTR(pname.as_ptr()), true);
    }
}

#[cfg(not(windows))]
mod none {
    use super::{ColorAdjust, Hdr, Monitor};
    pub fn monitors() -> Vec<Monitor> {
        Vec::new()
    }
    pub fn places() -> Vec<Monitor> {
        Vec::new()
    }
    pub fn set_brightness(_: isize, _: u32) -> bool {
        false
    }
    pub fn set_contrast(_: isize, _: u32) -> bool {
        false
    }
    pub fn set_hdr(_: &Hdr, _: bool) -> bool {
        false
    }
    pub fn apply_ramp(_: &str, _: &[[u16; 256]; 3]) -> bool {
        false
    }
    pub fn keep(_: &str, _: &ColorAdjust) -> Result<(), String> {
        Ok(())
    }
    pub fn forget(_: &str) {}
    pub fn uses(_: &str) -> (Option<bool>, Option<bool>) {
        (None, None)
    }
    pub fn use_again(_: &str, _: Option<bool>, _: Option<bool>) {}
    type Range = Option<(u32, u32, u32)>;
    pub fn levels(_: isize) -> (Range, Range) {
        (None, None)
    }
    pub fn sharpness(_: isize) -> Range {
        None
    }
    pub fn set_sharpness(_: isize, _: u32) -> bool {
        false
    }
    pub fn read_ramp(_: &str) -> Option<[[u16; 256]; 3]> {
        None
    }
    pub fn default_profile(_: &str) -> Option<String> {
        None
    }
}

#[cfg(not(windows))]
pub use none::{
    apply_ramp, default_profile, forget, keep, levels, monitors, places, read_ramp, set_brightness,
    set_contrast, set_hdr, set_sharpness, sharpness,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_neutral_adjustment_is_a_straight_line() {
        let r = ColorAdjust::default().ramp();
        for ch in &r {
            assert_eq!(ch[0], 0);
            assert_eq!(ch[255], 65535);
            assert_eq!(ch[128], (128.0f32 / 255.0 * 65535.0).round() as u16);
        }
    }

    #[test]
    fn every_curve_keeps_rising() {
        let a = ColorAdjust {
            red: 1.5,
            green: 0.5,
            blue: 1.2,
            gamma: 0.6,
            black: -0.2,
        };
        for ch in &a.ramp() {
            assert!(ch.windows(2).all(|w| w[1] >= w[0]));
        }
    }

    #[test]
    fn a_screen_s_colours_go_by_the_screen_its_output_shows_now() {
        let screen = |id: &str, interface: &str, active: bool| Known {
            id: id.into(),
            interface: interface.into(),
            active,
        };
        // The one that was on the output before comes first.
        let known = [
            screen("MONITOR/OLD/1", "DISPLAY#OLD#1", false),
            screen("MONITOR/NEW/2", "DISPLAY#NEW#2", true),
        ];
        let says = |shown| shown_now(&known, shown);
        assert_eq!(
            says(Some("display#new#2")).as_deref(),
            Some("MONITOR/NEW/2")
        );
        assert_eq!(says(None).as_deref(), Some("MONITOR/NEW/2"));
        assert_eq!(says(Some("")).as_deref(), Some("MONITOR/NEW/2"));
        // Both show it (one picture on two screens): the one asked for.
        let both = [
            screen("MONITOR/A/1", "DISPLAY#A#1", true),
            screen("MONITOR/B/2", "DISPLAY#B#2", true),
        ];
        let b = shown_now(&both, Some("DISPLAY#B#2"));
        assert_eq!(b.as_deref(), Some("MONITOR/B/2"));
        // Windows says of none that it shows: the first, as before.
        let quiet = [screen("MONITOR/A/1", "", false)];
        assert_eq!(shown_now(&quiet, None).as_deref(), Some("MONITOR/A/1"));
        assert_eq!(shown_now(&[], None), None);
    }

    #[cfg(windows)]
    #[test]
    fn every_screen_of_this_pc_has_an_id_of_its_own() {
        let mut ids: Vec<String> = monitors().into_iter().map(|m| m.monitor_id).collect();
        let all = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all, "two screens under one ID");
    }

    #[test]
    fn the_profile_is_well_formed() {
        let icc = icc_with_curve("test", &ColorAdjust::default().ramp());
        assert_eq!(
            u32::from_be_bytes(icc[0..4].try_into().unwrap()) as usize,
            icc.len()
        );
        assert_eq!(&icc[36..40], b"acsp");
        assert_eq!(&icc[12..16], b"mntr");
        let n = u32::from_be_bytes(icc[128..132].try_into().unwrap()) as usize;
        assert_eq!(n, 10);
        for i in 0..n {
            let e = 132 + i * 12;
            let off = u32::from_be_bytes(icc[e + 4..e + 8].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(icc[e + 8..e + 12].try_into().unwrap()) as usize;
            assert_eq!(off % 4, 0);
            assert!(off + len <= icc.len());
        }
    }
}
