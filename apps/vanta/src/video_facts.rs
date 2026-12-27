//! What the Desktop page and the video player need to know for `07`
//! P3.5: a video file's size, frame rate and whether it is HDR, read
//! through Media Foundation's own reader of the file; the PC's
//! power-saving graphics card, when it has one apart from its
//! high-performance card (the two Windows' Graphics settings name); and
//! whether a screen is in HDR mode.
//!
//! Reads only: no file, card or screen is changed. What a file is, once
//! read, is kept while VANTA runs ([`kept`]): the supervisor reads the
//! videos it plays as it starts them, so the Desktop page has them at once.

// Media Foundation and DXGI are COM: their calls need `unsafe`.
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use vanta_core::desktop::Facts;

use crate::lock_ext::LockSafe;

/// What each file read is, with the file's time then.
type Kept = HashMap<String, (Option<SystemTime>, Option<Facts>)>;

fn kept_files() -> &'static Mutex<Kept> {
    static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();
    KEPT.get_or_init(Mutex::default)
}

fn modified(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// What `path` was read to be, while the file is unchanged: `None` until
/// read; `Some(None)` when Windows could not open it.
pub fn kept(path: &str) -> Option<Option<Facts>> {
    let now = modified(path);
    kept_files()
        .lock_safe()
        .get(path)
        .filter(|(when, _)| *when == now)
        .map(|(_, facts)| *facts)
}

/// [`read`]s `path` unless it is kept, and keeps it.
pub fn read_kept(path: &str) -> Option<Facts> {
    if let Some(facts) = kept(path) {
        return facts;
    }
    let when = modified(path);
    let facts = read(Path::new(path));
    kept_files()
        .lock_safe()
        .insert(path.to_owned(), (when, facts));
    facts
}

/// The first video stream of `path`; `None` when Windows cannot open it.
#[cfg(windows)]
pub fn read(path: &Path) -> Option<Facts> {
    use windows::Win32::Media::MediaFoundation::{
        MFShutdown, MFStartup, MFSTARTUP_LITE, MF_VERSION,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    // SAFETY: COM and Media Foundation are started for this call and
    // stopped after it, each only when its start succeeded.
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let facts = if MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok() {
            let facts = read_started(path);
            let _ = MFShutdown();
            facts
        } else {
            None
        };
        if com {
            CoUninitialize();
        }
        facts
    }
}

#[cfg(not(windows))]
pub fn read(_: &Path) -> Option<Facts> {
    None
}

/// HDR's two transfer functions: PQ (HDR10) and HLG.
#[cfg(windows)]
fn is_hdr(transfer: u32) -> bool {
    use windows::Win32::Media::MediaFoundation::{MFVideoTransFunc_2084, MFVideoTransFunc_HLG};
    transfer == MFVideoTransFunc_2084.0 as u32 || transfer == MFVideoTransFunc_HLG.0 as u32
}

#[cfg(windows)]
fn read_started(path: &Path) -> Option<Facts> {
    use windows::core::HSTRING;
    use windows::Win32::Media::MediaFoundation::{
        IMFMediaType, MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Video,
        MFVideoFormat_NV12, MFVideoFormat_P010, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
        MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION,
        MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    };
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    // SAFETY: plain calls on a reader this function owns.
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None).ok()?;
        let native = reader.GetNativeMediaType(stream, 0).ok()?;
        let size = native.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
        let size = ((size >> 32) as u32, size as u32);
        if size.0 == 0 || size.1 == 0 {
            return None;
        }
        let rate = native
            .GetUINT64(&MF_MT_FRAME_RATE)
            .ok()
            .map(|r| ((r >> 32) as u32, r as u32))
            .filter(|(_, d)| *d > 0)
            .map_or(0.0, |(n, d)| f64::from(n) / f64::from(d));
        // The container says it, or the decoder does once it has read the
        // stream's header.
        let transfer = native.GetUINT32(&MF_MT_TRANSFER_FUNCTION).ok().or_else(|| {
            [MFVideoFormat_P010, MFVideoFormat_NV12]
                .iter()
                .find_map(|subtype| {
                    let wanted: IMFMediaType = MFCreateMediaType().ok()?;
                    wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok()?;
                    wanted.SetGUID(&MF_MT_SUBTYPE, subtype).ok()?;
                    reader.SetCurrentMediaType(stream, None, &wanted).ok()?;
                    reader
                        .GetCurrentMediaType(stream)
                        .ok()?
                        .GetUINT32(&MF_MT_TRANSFER_FUNCTION)
                        .ok()
                })
        });
        Some(Facts {
            size,
            rate,
            hdr: transfer.is_some_and(is_hdr),
        })
    }
}

/// The PC's power-saving graphics card and its name, when it has one
/// apart from its high-performance card (both real cards, not Windows'
/// software one).
#[cfg(windows)]
pub fn power_saving() -> Option<(windows::Win32::Graphics::Dxgi::IDXGIAdapter1, String)> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory6, DXGI_ADAPTER_DESC1,
        DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
        DXGI_GPU_PREFERENCE_MINIMUM_POWER,
    };
    // SAFETY: plain reads of the cards Windows lists.
    unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory1().ok()?;
        let low: IDXGIAdapter1 = factory
            .EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)
            .ok()?;
        let high: IDXGIAdapter1 = factory
            .EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            .ok()?;
        let (l, h) = (low.GetDesc1().ok()?, high.GetDesc1().ok()?);
        let real = |d: &DXGI_ADAPTER_DESC1| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0;
        let same = l.AdapterLuid.LowPart == h.AdapterLuid.LowPart
            && l.AdapterLuid.HighPart == h.AdapterLuid.HighPart;
        if !real(&l) || !real(&h) || same {
            return None;
        }
        let end = l
            .Description
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(l.Description.len());
        let name = String::from_utf16_lossy(&l.Description[..end]);
        Some((low, name.trim().to_owned()))
    }
}

/// The power-saving card's name (see [`power_saving`]).
#[cfg(windows)]
pub fn power_saving_name() -> Option<String> {
    power_saving().map(|(_, name)| name)
}

#[cfg(not(windows))]
pub fn power_saving_name() -> Option<String> {
    None
}

/// The screens (`HMONITOR`s) Windows has in HDR mode.
#[cfg(windows)]
pub fn screens_in_hdr() -> Vec<isize> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};
    let mut hdr = Vec::new();
    // SAFETY: plain reads of the cards and screens Windows lists.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return hdr;
        };
        let mut a = 0;
        while let Ok(adapter) = factory.EnumAdapters1(a) {
            a += 1;
            let mut o = 0;
            while let Ok(output) = adapter.EnumOutputs(o) {
                o += 1;
                let Ok(desc) = output.cast::<IDXGIOutput6>().and_then(|o| o.GetDesc1()) else {
                    continue;
                };
                if desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
                    hdr.push(desc.Monitor.0 as isize);
                }
            }
        }
    }
    hdr
}

#[cfg(not(windows))]
pub fn screens_in_hdr() -> Vec<isize> {
    Vec::new()
}
