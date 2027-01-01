//! The Windows side of the capture: screen, sound, screenshots.
#![allow(unsafe_code)]

mod aac;
pub mod audio;
mod blit;
mod convert;
mod door;
mod duplication;
mod encoder;
mod hands;
#[cfg(feature = "game-hook")]
pub mod inside;
mod over;
mod prove;
mod samples;
pub mod screens;
#[cfg(test)]
#[path = "../../../vanta-ui/tests/common/server.rs"]
mod server;
mod shade;
pub mod shots;
mod still;
mod taps;
pub mod trim;
pub mod video;
pub mod webcam;
mod wgc;

use crate::codec::Able;
use crate::source::Area;
use windows::core::{Error, HRESULT, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    CreateEventW, OpenProcess, QueryFullProcessImageNameW, SetEvent, WaitForSingleObject,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// An error with a message of ours.
pub fn fail(msg: &str) -> Error {
    Error::new(HRESULT(0x8000_4005_u32 as i32), msg)
}

/// The encoders of the graphics card the main screen is on, tried one by
/// one; none: only the software one. The thread has COM and Media
/// Foundation ready.
pub fn encoders() -> windows::core::Result<Vec<Able>> {
    let (device, ctx) = screens::named("")?.device()?;
    Ok(encoder::on(&device, &ctx))
}

/// The performance counter in 100 ns units: the clock WASAPI stamps sound
/// with, so video and sound share it.
pub fn qpc_100ns() -> i64 {
    let mut count = 0i64;
    // SAFETY: a valid out pointer.
    let _ = unsafe { QueryPerformanceCounter(&mut count) };
    qpc_to_100ns(count)
}

/// A reading of the performance counter in 100 ns units.
pub fn qpc_to_100ns(count: i64) -> i64 {
    let mut freq = 0i64;
    // SAFETY: a valid out pointer.
    let _ = unsafe { QueryPerformanceFrequency(&mut freq) };
    let freq = freq.max(1);
    (count / freq) * 10_000_000 + (count % freq) * 10_000_000 / freq
}

/// How long the PC has been awake, in 100 ns units: a time that stands
/// still while it sleeps.
fn awake_100ns() -> i64 {
    let mut time = 0u64;
    // SAFETY: a valid out pointer.
    let _ = unsafe { QueryUnbiasedInterruptTime(&mut time) };
    time as i64
}

/// The capture's own clock: the performance counter with the time spent
/// paused or asleep taken out, so what was captured before a pause and after it join
/// with no hole in a clip; and as fast as the sound card counts, so that
/// video and sound stay together for hours.
pub use prove::prove;

pub mod clock {
    use super::{awake_100ns, qpc_100ns};
    use crate::pace::{Awake, Course};
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::{Condvar, Mutex};

    static AWAKE: Mutex<Awake> = Mutex::new(Awake::NEW);
    /// When the pause running now began, in the time awake (0 = not
    /// paused).
    static PAUSED_AT: AtomicI64 = AtomicI64::new(0);
    /// All the finished pauses, added up.
    static PAUSED_TOTAL: AtomicI64 = AtomicI64::new(0);
    static GATE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());
    static COURSE: Mutex<(Course, f64)> = Mutex::new((Course::STRAIGHT, 0.0));

    /// A reading of the performance counter with the PC's sleeps taken out.
    fn awake(qpc: i64) -> i64 {
        let mut awake = AWAKE.lock().unwrap_or_else(|e| e.into_inner());
        awake.look(qpc_100ns(), awake_100ns());
        awake.at(qpc)
    }

    /// The capture's time for one in the time awake.
    fn time(awake: i64) -> i64 {
        let course = COURSE.lock().unwrap_or_else(|e| e.into_inner()).0;
        course.at(awake - PAUSED_TOTAL.load(Ordering::Acquire))
    }

    /// The capture's time for a performance counter reading.
    pub fn of(qpc: i64) -> i64 {
        time(awake(qpc))
    }

    /// Goes this much faster than the performance counter from now on.
    /// Less than a millionth is not worth a turn.
    pub fn bend(by: f64) {
        let now = awake(qpc_100ns()) - PAUSED_TOTAL.load(Ordering::Acquire);
        let mut course = COURSE.lock().unwrap_or_else(|e| e.into_inner());
        if (course.1 - by).abs() >= 1e-6 {
            course.1 = by;
            course.0.bend(now, by);
        }
    }

    /// The capture's time now; it stands still while paused.
    pub fn now() -> i64 {
        match PAUSED_AT.load(Ordering::Acquire) {
            0 => of(qpc_100ns()),
            at => time(at),
        }
    }

    pub fn paused() -> bool {
        PAUSED_AT.load(Ordering::Acquire) != 0
    }

    pub fn pause() {
        let at = awake(qpc_100ns());
        let _ = PAUSED_AT.compare_exchange(0, at, Ordering::AcqRel, Ordering::Acquire);
    }

    pub fn resume() {
        let _held = GATE.0.lock().unwrap_or_else(|e| e.into_inner());
        let at = PAUSED_AT.load(Ordering::Acquire);
        if at != 0 {
            PAUSED_TOTAL.fetch_add(awake(qpc_100ns()) - at, Ordering::AcqRel);
            PAUSED_AT.store(0, Ordering::Release);
        }
        GATE.1.notify_all();
    }

    /// Sleeps for as long as the capture is paused. True when it was.
    pub fn wait_while_paused() -> bool {
        if !paused() {
            return false;
        }
        let mut held = GATE.0.lock().unwrap_or_else(|e| e.into_inner());
        while paused() {
            held = GATE.1.wait(held).unwrap_or_else(|e| e.into_inner());
        }
        true
    }
}

/// A bell another thread rings to wake the one that sleeps on it. Rung
/// while nobody sleeps, it wakes the next to.
pub struct Bell(HANDLE);

// SAFETY: an event handle may be used from any thread.
unsafe impl Send for Bell {}
// SAFETY: as above.
unsafe impl Sync for Bell {}

impl Bell {
    pub fn new() -> windows::core::Result<Self> {
        // SAFETY: an event of this process, closed in `drop`.
        Ok(Self(unsafe { CreateEventW(None, false, false, None)? }))
    }

    pub fn ring(&self) {
        // SAFETY: a live event.
        let _ = unsafe { SetEvent(self.0) };
    }

    /// For Windows to ring it.
    pub(crate) fn handle(&self) -> HANDLE {
        self.0
    }

    /// Sleeps until it rings, `time` at most. True when it rang.
    pub fn wait(&self, time: std::time::Duration) -> bool {
        // Rounded up: a wait of no time would come back again and again
        // until the moment it is for.
        let ms = time.as_micros().div_ceil(1000).min(60_000) as u32;
        // SAFETY: a live event.
        unsafe { WaitForSingleObject(self.0, ms) == WAIT_OBJECT_0 }
    }
}

impl Drop for Bell {
    fn drop(&mut self) {
        // SAFETY: made in `new`, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// A texture that stays on the graphics card.
pub(crate) fn texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    bind: u32,
) -> windows::core::Result<ID3D11Texture2D> {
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

/// A part of a picture as BGRA rows, for a screenshot: the one time pixels
/// leave the graphics card unencoded.
pub(crate) fn read_back(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    picture: &ID3D11Texture2D,
    area: Area,
) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    let (format, each) = (DXGI_FORMAT_B8G8R8A8_UNORM, 4);
    let mut out = rows_of(device, ctx, picture, area, (format, each))?;
    // Opaque: the desktop's alpha is not meant to be seen.
    for px in out.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    Ok((area.w, area.h, out))
}

/// A part of a picture as it is: its format, and the bytes a pixel has.
pub(crate) fn rows_of(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    picture: &ID3D11Texture2D,
    area: Area,
    (format, each): (DXGI_FORMAT, usize),
) -> windows::core::Result<Vec<u8>> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: area.w,
        Height: area.h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let from = D3D11_BOX {
        left: area.x as u32,
        top: area.y as u32,
        front: 0,
        right: area.x as u32 + area.w,
        bottom: area.y as u32 + area.h,
        back: 1,
    };
    // SAFETY: a staging copy of a part inside the picture, mapped for
    // reading and unmapped.
    unsafe {
        let mut t = None;
        device.CreateTexture2D(&desc, None, Some(&mut t))?;
        let staging = t.ok_or_else(|| fail("no staging texture"))?;
        ctx.CopySubresourceRegion(&staging, 0, 0, 0, 0, picture, 0, Some(&from));
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let row = area.w as usize * each;
        let mut out = Vec::with_capacity(row * area.h as usize);
        for y in 0..area.h as usize {
            out.extend_from_slice(std::slice::from_raw_parts(
                map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                row,
            ));
        }
        ctx.Unmap(&staging, 0);
        Ok(out)
    }
}

/// The name of the program in front ("Sekiro"), for the clip's folder.
/// `None` for the desktop and for VANTA itself.
pub fn foreground_name() -> Option<String> {
    let mut pid = 0u32;
    // SAFETY: plain queries.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    program_of(pid)
}

/// The name of the program with this process id.
pub fn program_of(pid: u32) -> Option<String> {
    let path = image_path(pid).filter(|_| pid != 0)?;
    // The game's own name when its file carries one ("Elden Ring" rather
    // than "eldenring"), as the NVIDIA app names its folders.
    crate::names::program_name(&path)?;
    product_name(&path)
        .and_then(|n| crate::names::folder_safe(&n))
        .or_else(|| crate::names::program_name(&path))
}

/// The program a process runs; `None` when it may not be asked.
fn image_path(pid: u32) -> Option<String> {
    // SAFETY: plain queries; the process handle is closed.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(process);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// The product name stored in a program's file, if it reads like a name.
fn product_name(path: &str) -> Option<String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    let file = HSTRING::from(path);
    // SAFETY: the buffer is sized by the first call; the pointers returned
    // by VerQueryValueW point into it and are read before it is dropped.
    unsafe {
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&file, None, size, data.as_mut_ptr().cast()).ok()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let mut langs = Vec::new();
        if VerQueryValueW(
            data.as_ptr().cast(),
            &HSTRING::from("\\VarFileInfo\\Translation"),
            &mut ptr,
            &mut len,
        )
        .as_bool()
            && len >= 4
        {
            let pairs = std::slice::from_raw_parts(ptr as *const u16, (len / 2) as usize);
            for pair in pairs.chunks(2) {
                if pair.len() == 2 {
                    langs.push(format!("{:04x}{:04x}", pair[0], pair[1]));
                }
            }
        }
        langs.extend(["040904b0".to_owned(), "040904e4".to_owned()]);
        for key in ["ProductName", "FileDescription"] {
            for lang in &langs {
                let query = HSTRING::from(format!("\\StringFileInfo\\{lang}\\{key}"));
                if VerQueryValueW(
                    data.as_ptr().cast(),
                    PCWSTR(query.as_ptr()),
                    &mut ptr,
                    &mut len,
                )
                .as_bool()
                    && len > 1
                {
                    let text = std::slice::from_raw_parts(ptr as *const u16, len as usize);
                    let text = String::from_utf16_lossy(text);
                    let text = text.trim_end_matches('\0').trim();
                    if crate::names::looks_like_a_name(text) {
                        return Some(text.to_owned());
                    }
                }
            }
        }
        None
    }
}

/// The process a window is of; `None` once it is closed. A Store app's
/// window is drawn in a frame of Windows' own: the app is inside.
pub fn process_of(window: isize) -> Option<u32> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::EnumChildWindows;
    unsafe extern "system" fn look(child: HWND, found: LPARAM) -> BOOL {
        // SAFETY: the pair below, alive while Windows calls this.
        let (frame, inside) = unsafe { &mut *(found.0 as *mut (u32, u32)) };
        // SAFETY: a plain question about a window.
        unsafe { GetWindowThreadProcessId(child, Some(inside)) };
        BOOL::from(*inside == *frame || *inside == 0)
    }
    let window = HWND(window as *mut _);
    let mut pid = 0u32;
    // SAFETY: any value may be asked about.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    let frame = image_path(pid).is_some_and(|p| {
        let name = p.rsplit('\\').next().unwrap_or_default();
        name.eq_ignore_ascii_case("ApplicationFrameHost.exe")
    });
    if frame {
        let mut found = (pid, 0u32);
        // SAFETY: the callback uses `found` only during the call.
        let _ =
            unsafe { EnumChildWindows(Some(window), Some(look), LPARAM(&raw mut found as isize)) };
        if found.1 != 0 {
            return Some(found.1);
        }
    }
    Some(pid)
}

/// These processes, each with its program's name and what started it.
/// `pids`: which, and whether each plays at this moment.
pub(crate) fn programs(pids: &[(u32, bool)]) -> Vec<crate::listen::Playing> {
    use std::collections::HashMap;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut all: HashMap<u32, (u32, String)> = HashMap::new();
    // SAFETY: a snapshot of our own, closed after it was read into a sized
    // structure.
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return Vec::new();
        };
        let mut one = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(list, &mut one).is_ok();
        while more {
            let end = one.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&one.szExeFile[..end]);
            all.insert(one.th32ProcessID, (one.th32ParentProcessID, name));
            more = Process32NextW(list, &mut one).is_ok();
        }
        let _ = CloseHandle(list);
    }
    let known = pids.iter().filter_map(|(pid, now)| {
        let (above, name) = all.get(pid).filter(|p| crate::listen::plays(&p.1))?;
        let (mut child, mut above, mut parents) = (*pid, *above, Vec::new());
        // One that has ended may have left its number to another, begun later.
        while let Some((next, name)) = all
            .get(&above)
            .filter(|_| above != 0 && parents.len() < 32 && began(above) <= began(child))
        {
            parents.push((above, name.clone()));
            (child, above) = (above, *next);
        }
        Some(crate::listen::Playing {
            pid: *pid,
            now: *now,
            name: name.clone(),
            parents,
        })
    });
    known.collect()
}

/// When a process began; `None` when it may not be asked.
fn began(pid: u32) -> Option<u64> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetProcessTimes;
    // SAFETY: a handle opened here and closed; valid out pointers.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut t = [FILETIME::default(); 4];
        let [a, b, c, d] = &mut t;
        let read = GetProcessTimes(h, a, b, c, d);
        let _ = CloseHandle(h);
        read.ok()?;
        Some(u64::from(t[0].dwHighDateTime) << 32 | u64::from(t[0].dwLowDateTime))
    }
}

/// A device of Windows' own software renderer: the tests of what is drawn
/// need no graphics card.
#[cfg(test)]
pub(crate) fn on_the_processor() -> (ID3D11Device, ID3D11DeviceContext) {
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};
    let (mut d, mut c) = (None, None);
    // SAFETY: a plain set-up call.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )
        .unwrap();
    }
    (d.unwrap(), c.unwrap())
}
