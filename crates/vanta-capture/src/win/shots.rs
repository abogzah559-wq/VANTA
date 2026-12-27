//! A screenshot's files, by Windows' own encoders (WebP: ours, Windows only
//! reads it), and the clipboard.

use super::fail;
use crate::shot::{dib, Kind};
use std::path::Path;
use windows::core::{w, Error, Result, GUID, HSTRING, PWSTR};
use windows::Win32::Foundation::{GlobalFree, GENERIC_WRITE, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_DIB;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

/// How good a JPEG is, of 1: text stays clean.
const JPEG: f32 = 0.95;

/// A picture as it was captured.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub width: u32,
    pub height: u32,
    /// Rows of BGRA, as every screen shows it.
    pub bgra: Vec<u8>,
    /// Of a screen in HDR, if it was asked for: its light, four half floats
    /// a pixel (scRGB).
    pub light: Option<Vec<u8>>,
}

/// Rows of pixels in one of WIC's formats.
struct Rows<'a> {
    size: (u32, u32),
    format: GUID,
    /// Bytes a pixel.
    each: u32,
    data: &'a [u8],
}

/// An encoder's option.
enum How {
    Share(&'static str, f32),
    Pick(&'static str, u8),
}

fn set(bag: &IPropertyBag2, how: &How) -> Result<()> {
    let (name, value) = match how {
        How::Share(name, v) => (name, VARIANT::from(*v)),
        How::Pick(name, v) => (name, VARIANT::from(*v)),
    };
    let mut name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let option = PROPBAG2 {
        pstrName: PWSTR(name.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: the name and the value outlive the call, which copies them.
    unsafe { bag.Write(1, &option, &value) }
}

fn encode(path: &Path, container: &GUID, rows: &Rows, hows: &[How]) -> Result<()> {
    // SAFETY: WIC objects created and used here; the rows are as long as
    // their size says.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
        let encoder = factory.CreateEncoder(container, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut bag) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut bag)?;
        let frame = frame.ok_or_else(|| fail("no frame"))?;
        if let Some(bag) = &bag {
            for how in hows {
                set(bag, how)?;
            }
        }
        frame.Initialize(bag.as_ref())?;
        let (w, h) = rows.size;
        frame.SetSize(w, h)?;
        let mut format = rows.format;
        frame.SetPixelFormat(&mut format)?;
        if format == rows.format {
            frame.WritePixels(h, w * rows.each, rows.data)?;
        } else {
            // A JPEG has no room for what a fourth byte says.
            let from =
                factory.CreateBitmapFromMemory(w, h, &rows.format, w * rows.each, rows.data)?;
            let turned = WICConvertBitmapSource(&format, &from)?;
            frame.WriteSource(&turned, std::ptr::null())?;
        }
        frame.Commit()?;
        encoder.Commit()
    }
}

fn webp(path: &Path, shot: &Shot) -> std::io::Result<()> {
    let rgb: Vec<u8> = shot
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    let out = std::io::BufWriter::new(std::fs::File::create_new(path)?);
    image_webp::WebPEncoder::new(out)
        .encode(&rgb, shot.width, shot.height, image_webp::ColorType::Rgb8)
        .map_err(|e| match e {
            image_webp::EncodingError::IoError(e) => e,
            e => std::io::Error::other(e),
        })
}

/// An error of Windows' as what it is: a drive that is full among them.
fn plain(e: Error) -> std::io::Error {
    let code = e.code().0 as u32;
    if code >> 16 == 0x8007 {
        std::io::Error::from_raw_os_error((code & 0xFFFF) as i32)
    } else {
        std::io::Error::other(e)
    }
}

/// What `done` left at `path` goes if it is not whole.
fn whole(path: &Path, done: std::io::Result<()>) -> std::io::Result<()> {
    done.inspect_err(|e| {
        // One that was there before is somebody else's.
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            let _ = std::fs::remove_file(path);
        }
    })
}

/// Writes the picture as a file of this kind.
pub fn write(path: &Path, kind: Kind, shot: &Shot) -> std::io::Result<()> {
    let rows = Rows {
        size: (shot.width, shot.height),
        format: GUID_WICPixelFormat32bppBGRA,
        each: 4,
        data: &shot.bgra,
    };
    // A JPEG's colours as fine as its light: thin coloured text.
    let fine = WICJpegYCrCbSubsampling444.0 as u8;
    let jpeg = [
        How::Share("ImageQuality", JPEG),
        How::Pick("JpegYCrCbSubsampling", fine),
    ];
    let done = match kind {
        Kind::Png => encode(path, &GUID_ContainerFormatPng, &rows, &[]),
        Kind::Jpeg => encode(path, &GUID_ContainerFormatJpeg, &rows, &jpeg),
        Kind::Webp => return whole(path, webp(path, shot)),
    };
    whole(path, done.map_err(plain))
}

/// Writes an HDR screen's light as a JPEG XR, which Windows' Photos shows
/// in HDR. Nothing, for a picture that has none.
pub fn write_light(path: &Path, shot: &Shot) -> std::io::Result<()> {
    let Some(light) = &shot.light else {
        return Ok(());
    };
    let rows = Rows {
        size: (shot.width, shot.height),
        format: GUID_WICPixelFormat64bppRGBAHalf,
        each: 8,
        data: light,
    };
    let hows = [How::Share("ImageQuality", JPEG)];
    let done = encode(path, &GUID_ContainerFormatWmp, &rows, &hows);
    whole(path, done.map_err(plain))
}

/// Puts the picture on the clipboard.
pub fn copy(shot: &Shot) -> Result<()> {
    put(CF_DIB.0, &dib(shot.width, shot.height, &shot.bgra))
}

/// Puts `data` on the clipboard, as `format` has it, and nothing else.
pub fn put(format: u16, data: &[u8]) -> Result<()> {
    // SAFETY: a window nobody sees owns the clipboard while it is filled;
    // the memory is as long as what is copied into it, and is Windows' once
    // it is handed over.
    unsafe {
        let owner = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?;
        let done = fill(owner, format, data);
        let _ = DestroyWindow(owner);
        done
    }
}

/// # Safety
/// `owner` is a window of this thread.
unsafe fn fill(owner: HWND, format: u16, data: &[u8]) -> Result<()> {
    // Another program may have it open for a moment.
    let mut opened = OpenClipboard(Some(owner));
    for _ in 0..20 {
        if opened.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
        opened = OpenClipboard(Some(owner));
    }
    opened?;
    let put = || -> Result<()> {
        EmptyClipboard()?;
        let memory: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, data.len())?;
        let at = GlobalLock(memory).cast::<u8>();
        if at.is_null() {
            let _ = GlobalFree(Some(memory));
            return Err(fail("no memory for the clipboard"));
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), at, data.len());
        let _ = GlobalUnlock(memory);
        if let Err(e) = SetClipboardData(format.into(), Some(HANDLE(memory.0))) {
            let _ = GlobalFree(Some(memory));
            return Err(e);
        }
        Ok(())
    };
    let done = put();
    let _ = CloseClipboard();
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slope of colours with a thin red line.
    fn picture() -> Shot {
        let (w, h) = (64u32, 40u32);
        let bgra = (0..h)
            .flat_map(|y| {
                (0..w).flat_map(move |x| match x {
                    20 => [0, 0, 255, 255],
                    _ => [x as u8 * 3, y as u8 * 5, 90, 255],
                })
            })
            .collect();
        Shot {
            width: w,
            height: h,
            bgra,
            light: None,
        }
    }

    /// What a file has, by Windows' decoder.
    fn read(path: &Path, format: &GUID, each: u32) -> (u32, u32, Vec<u8>) {
        // SAFETY: WIC objects made and used here, a buffer of the size said.
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let name = HSTRING::from(path.as_os_str());
            let decoder = factory
                .CreateDecoderFromFilename(
                    &name,
                    None,
                    windows::Win32::Foundation::GENERIC_READ,
                    WICDecodeMetadataCacheOnLoad,
                )
                .unwrap();
            let frame = decoder.GetFrame(0).unwrap();
            let turned = WICConvertBitmapSource(format, &frame).unwrap();
            let (mut w, mut h) = (0, 0);
            turned.GetSize(&mut w, &mut h).unwrap();
            let mut px = vec![0; (w * h * each) as usize];
            turned
                .CopyPixels(std::ptr::null(), w * each, &mut px)
                .unwrap();
            (w, h, px)
        }
    }

    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("shots-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn com() {
        // SAFETY: this test's thread joins once.
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            );
        }
    }

    #[test]
    fn each_kind_of_file_has_the_picture() {
        com();
        let dir = Dir::new("kinds");
        let shot = picture();
        for kind in Kind::ALL {
            let path = dir.0.join(format!("a.{}", kind.word()));
            write(&path, kind, &shot).unwrap();
            if kind == Kind::Webp && crate::win::server::server() {
                eprintln!("a server has no decoder of WebP: not read");
                continue;
            }
            let (w, h, px) = read(&path, &GUID_WICPixelFormat32bppBGRA, 4);
            assert_eq!((w, h), (shot.width, shot.height), "{kind:?}");
            let far = px.iter().zip(&shot.bgra).map(|(a, b)| a.abs_diff(*b));
            let far = far.max().unwrap();
            // A JPEG is near, the red line too; the others are exact.
            let most = if kind == Kind::Jpeg { 24 } else { 0 };
            assert!(far <= most, "{kind:?}: {far} off");
        }
    }

    #[test]
    fn an_hdr_screens_light_is_kept_past_white() {
        com();
        let dir = Dir::new("light");
        let mut shot = picture();
        let path = dir.0.join("a.jxr");
        write_light(&path, &shot).unwrap();
        assert!(!path.exists(), "it has no light");
        // Half floats: 6.0 is brighter than white (1.0).
        let (six, one) = (0x4600u16, 0x3C00u16);
        let pixels = (shot.width * shot.height) as usize;
        let light: Vec<u8> = (0..pixels)
            .flat_map(|i| {
                let v = if i < pixels / 2 { six } else { one };
                [v, v, v, one]
            })
            .flat_map(u16::to_le_bytes)
            .collect();
        shot.light = Some(light);
        write_light(&path, &shot).unwrap();
        let (w, h, px) = read(&path, &GUID_WICPixelFormat128bppRGBAFloat, 16);
        assert_eq!((w, h), (shot.width, shot.height));
        let float = |i: usize| f32::from_le_bytes(px[i * 16..i * 16 + 4].try_into().unwrap());
        assert!((float(5) - 6.0).abs() < 0.2, "{}", float(5));
        assert!(
            (float(pixels - 5) - 1.0).abs() < 0.1,
            "{}",
            float(pixels - 5)
        );
    }
}
