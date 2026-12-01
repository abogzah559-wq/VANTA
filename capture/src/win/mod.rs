//! The Windows side of the capture: screen, sound, screenshots.
#![allow(unsafe_code)]

pub mod audio;
pub mod video;

use std::path::Path;
use windows::core::{Error, HRESULT, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GENERIC_WRITE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// An error with a message of ours.
pub fn fail(msg: &str) -> Error {
    Error::new(HRESULT(0x8000_4005_u32 as i32), msg)
}

/// The performance counter in 100 ns units: the clock WASAPI stamps sound
/// with, so video and sound share it.
pub fn qpc_100ns() -> i64 {
    let mut count = 0i64;
    let mut freq = 0i64;
    // SAFETY: valid out pointers.
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut freq);
    }
    let freq = freq.max(1);
    (count / freq) * 10_000_000 + (count % freq) * 10_000_000 / freq
}

/// Writes BGRA rows as a PNG.
pub fn write_png(path: &Path, w: u32, h: u32, bgra: &[u8]) -> windows::core::Result<()> {
    // SAFETY: WIC objects created and used here; the pixel slice is
    // exactly w * h * 4 bytes.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(|| fail("no frame"))?;
        frame.Initialize(None)?;
        frame.SetSize(w, h)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        frame.WritePixels(h, w * 4, bgra)?;
        frame.Commit()?;
        encoder.Commit()?;
        Ok(())
    }
}

/// The name of the program in front ("Sekiro"), for the clip's folder.
/// `None` for the desktop and for 3zT Rig itself.
pub fn foreground_name() -> Option<String> {
    // SAFETY: plain queries; the process handle is closed.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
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
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        // The game's own name when its file carries one ("Elden Ring"
        // rather than "eldenring"), as the NVIDIA app names its folders.
        crate::names::program_name(&path)?;
        product_name(&path)
            .and_then(|n| crate::names::folder_safe(&n))
            .or_else(|| crate::names::program_name(&path))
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
