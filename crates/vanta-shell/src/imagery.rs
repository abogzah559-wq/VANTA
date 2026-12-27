//! Bounded image decoding for icons (`04` S1.4): a Store app's logo files
//! and the pictures VANTA makes for an app. A port of the decoding part of
//! Muelle 0.1.34's `crates/muelle-shell/src/imagery.rs` (MIT), with its
//! test; its wallpaper preview and round crop are not used by the bar.
//! VANTA's own: [`decode_filling`] (a logo fills the size asked for, as
//! Windows draws it) and [`smaller`] (an icon made smaller with an area
//! filter).
#![allow(unsafe_code)]

use windows::Win32::{
    Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
        WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
        WICBitmapInterpolationModeHighQualityCubic, WICBitmapPaletteTypeCustom,
        WICDecodeMetadataCacheOnDemand,
    },
    System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    UI::Shell::SHCreateMemStream,
};

use crate::icons::IconImage;

/// The largest file read: a logo or an icon is far smaller.
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// The longest edge a picture given for an app's icon is read at
/// ([`picture`]): the icon pipeline's master.
pub const PICTURE: u32 = 1024;

/// `bytes` decoded, no larger than `side` pixels on its long edge (never
/// made larger), premultiplied BGRA. The caller initializes COM. Limits
/// are checked before any pixel is decoded; only the scaled pixels are
/// kept. No URI fetching or shell extensions.
#[must_use]
pub fn decode(bytes: &[u8], side: u32, max_pixels: u64) -> Option<IconImage> {
    decode_frame(bytes, 0, side, max_pixels)
}

/// The index, width and height of the largest picture in the file, which
/// for an `.ico` holds several. The caller initializes COM.
#[must_use]
pub fn largest_frame(bytes: &[u8]) -> Option<(u32, u32, u32)> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return None;
    }
    // SAFETY: the bytes and every WIC object live through the queries.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateMemStream(Some(bytes))?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let count = decoder.GetFrameCount().ok()?.min(64);
        (0..count)
            .filter_map(|index| {
                let frame = decoder.GetFrame(index).ok()?;
                let (mut width, mut height) = (0, 0);
                frame.GetSize(&mut width, &mut height).ok()?;
                Some((index, width, height))
            })
            .max_by_key(|&(_, width, height)| u64::from(width) * u64::from(height))
    }
}

/// Like [`decode`], but its long edge made exactly `side` pixels, larger
/// too when the picture is smaller: a logo fills the square it is drawn
/// in, as Windows draws it.
#[must_use]
pub fn decode_filling(bytes: &[u8], side: u32, max_pixels: u64) -> Option<IconImage> {
    scaled(bytes, 0, side, max_pixels, true)
}

/// A picture given for an app's icon (`07` P1.4), in any format Windows
/// Imaging Component decodes here (PNG, JPEG, BMP, GIF, TIFF, WebP, ICO,
/// JPEG XR, HEIF and AVIF when their codecs are installed): its largest
/// frame, the first of those as large (an icon's largest size, a GIF's
/// first frame, a TIFF's first page), its long edge no larger than `side`
/// (at most [`PICTURE`]) and never made larger, premultiplied BGRA. The
/// caller initializes COM.
#[must_use]
pub fn picture(bytes: &[u8], side: u32, max_pixels: u64) -> Option<IconImage> {
    if !(1..=PICTURE).contains(&side) {
        return None;
    }
    let index = first_largest(bytes)?;
    read(bytes, index, side, max_pixels, false)
}

/// The largest file read for a photograph, and its longest edge as read.
const PHOTO_BYTES: usize = 256 * 1024 * 1024;
pub const PHOTO: u32 = 4096;

/// A picture given for a theme (`04` S6), in any format Windows Imaging
/// Component decodes here: its largest frame, no larger than `side` pixels
/// on its long edge (at most [`PHOTO`]) and never made larger, turned the
/// way its camera says it is to be seen, premultiplied BGRA. The caller
/// initializes COM.
#[must_use]
pub fn photo(bytes: &[u8], side: u32, max_pixels: u64) -> Option<IconImage> {
    if !(1..=PHOTO).contains(&side) || bytes.len() > PHOTO_BYTES {
        return None;
    }
    let index = first_largest_of(bytes)?;
    let image = read_whole(bytes, index, side, max_pixels, false)?;
    Some(turned(image, orientation(bytes, index)))
}

/// How a photograph is to be turned: its camera's note (EXIF), 1 to 8; 1
/// when it has none. A HEIF picture's decoder turns it itself.
fn orientation(bytes: &[u8], index: u32) -> u16 {
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    // SAFETY: the bytes and every WIC object live through the queries.
    let noted = unsafe {
        let ask = || -> Option<PROPVARIANT> {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let stream = SHCreateMemStream(Some(bytes))?;
            let decoder = factory
                .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
                .ok()?;
            let notes = decoder
                .GetFrame(index)
                .ok()?
                .GetMetadataQueryReader()
                .ok()?;
            let mut value = PROPVARIANT::default();
            notes
                .GetMetadataByName(windows::core::w!("/app1/ifd/{ushort=274}"), &mut value)
                .ok()?;
            Some(value)
        };
        ask()
    };
    noted
        .and_then(|v| u16::try_from(&v).ok())
        .filter(|v| (1..=8).contains(v))
        .unwrap_or(1)
}

/// `image` turned as the camera's note `orientation` says (EXIF's 1 to 8).
fn turned(image: IconImage, orientation: u16) -> IconImage {
    if !(2..=8).contains(&orientation) {
        return image;
    }
    let (w, h) = (image.width as usize, image.height as usize);
    let across = orientation >= 5;
    let (tw, th) = if across { (h, w) } else { (w, h) };
    let mut bgra = Vec::with_capacity(image.bgra.len());
    let pixels = image.bgra.as_chunks::<4>().0;
    for y in 0..th {
        for x in 0..tw {
            let (sx, sy) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            bgra.extend(pixels.get(sy * w + sx).copied().unwrap_or_default());
        }
    }
    IconImage {
        width: tw as u32,
        height: th as u32,
        bgra,
    }
}

/// The first of the file's largest frames.
fn first_largest(bytes: &[u8]) -> Option<u32> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    first_largest_of(bytes)
}

/// [`first_largest`] of a file of any size.
fn first_largest_of(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    // SAFETY: the bytes and every WIC object live through the queries.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateMemStream(Some(bytes))?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let count = decoder.GetFrameCount().ok()?.min(64);
        let mut best: Option<(u32, u64)> = None;
        for index in 0..count {
            let Ok(frame) = decoder.GetFrame(index) else {
                continue;
            };
            let (mut width, mut height) = (0, 0);
            if frame.GetSize(&mut width, &mut height).is_err() {
                continue;
            }
            let area = u64::from(width) * u64::from(height);
            if best.is_none_or(|(_, a)| area > a) {
                best = Some((index, area));
            }
        }
        best.map(|(index, _)| index)
    }
}

/// Like [`decode`], for the picture at `index` in the file.
#[must_use]
pub fn decode_frame(bytes: &[u8], index: u32, side: u32, max_pixels: u64) -> Option<IconImage> {
    scaled(bytes, index, side, max_pixels, false)
}

/// `image` (premultiplied BGRA) made `side` pixels square with WIC's Fant
/// filter, an area average: each pixel is what the larger picture shows
/// over its square, as sharp as a picture of that size can be.
#[must_use]
pub fn smaller(image: &IconImage, side: u32) -> Option<IconImage> {
    if side == 0 || side > image.width || side > image.height {
        return None;
    }
    // SAFETY: the pixels outlive the bitmap made from them; the buffer
    // read into is sized for its stride.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let bitmap = factory
            .CreateBitmapFromMemory(
                image.width,
                image.height,
                &GUID_WICPixelFormat32bppPBGRA,
                image.width * 4,
                &image.bgra,
            )
            .ok()?;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&bitmap, side, side, WICBitmapInterpolationModeFant)
            .ok()?;
        let mut bgra = vec![0u8; (side * side * 4) as usize];
        scaler
            .CopyPixels(std::ptr::null(), side * 4, &mut bgra)
            .ok()?;
        Some(IconImage {
            width: side,
            height: side,
            bgra,
        })
    }
}

/// The picture at `index`, its long edge `side` pixels: never larger than
/// it is unless `fill`.
fn scaled(bytes: &[u8], index: u32, side: u32, max_pixels: u64, fill: bool) -> Option<IconImage> {
    if !(1..=512).contains(&side) {
        return None;
    }
    read(bytes, index, side, max_pixels, fill)
}

/// [`scaled`] for any side asked for.
fn read(bytes: &[u8], index: u32, side: u32, max_pixels: u64, fill: bool) -> Option<IconImage> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    read_whole(bytes, index, side, max_pixels, fill)
}

/// [`read`] of a file of any size.
fn read_whole(
    bytes: &[u8],
    index: u32,
    side: u32,
    max_pixels: u64,
    fill: bool,
) -> Option<IconImage> {
    if bytes.is_empty() || side == 0 {
        return None;
    }
    // SAFETY: the bytes and every WIC object live until CopyPixels is done;
    // the buffer is sized for its exact stride.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateMemStream(Some(bytes))?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(index).ok()?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height).ok()?;
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > max_pixels {
            return None;
        }
        let long = width.max(height);
        let divisor = if fill { long } else { long.max(side) };
        // Made larger: a smooth cubic; smaller: the area average.
        let mode = if side > long {
            WICBitmapInterpolationModeHighQualityCubic
        } else {
            WICBitmapInterpolationModeFant
        };
        width = ((u64::from(width) * u64::from(side)) / u64::from(divisor)).max(1) as u32;
        height = ((u64::from(height) * u64::from(side)) / u64::from(divisor)).max(1) as u32;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, width, height, mode).ok()?;
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let mut bgra = vec![0; (width * height * 4) as usize];
        converter
            .CopyPixels(std::ptr::null(), width * 4, &mut bgra)
            .ok()?;
        Some(IconImage {
            width,
            height,
            bgra,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_decoder_limits_images_and_rejects_corrupt_inputs() -> windows::core::Result<()> {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
        // SAFETY: this test owns and balances its thread's COM.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        let bytes = include_bytes!("../../../assets/icon-256.png");
        let image = decode(bytes, 32, 1_000_000);
        let too_many_pixels = decode(bytes, 32, 1);
        let corrupt = decode(b"not an encoded image", 32, 1_000_000);
        let largest = largest_frame(bytes);
        // SAFETY: pairs the CoInitializeEx above.
        unsafe {
            CoUninitialize();
        }
        let image = image.ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        assert!(image.width <= 32 && image.height <= 32);
        assert_eq!(image.bgra.len(), (image.width * image.height * 4) as usize);
        assert!(too_many_pixels.is_none() && corrupt.is_none());
        assert_eq!(largest, Some((0, 256, 256)));
        assert!(decode(bytes, 0, 1_000_000).is_none());
        assert!(decode(bytes, 513, 1_000_000).is_none());
        Ok(())
    }

    #[test]
    fn native_a_picture_is_read_from_its_largest_frame() {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
        // SAFETY: this test owns and balances its thread's COM.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let ico = include_bytes!("../../../assets/icon.ico");
        let png = include_bytes!("../../../assets/icon-512.png");
        let largest = largest_frame(ico);
        let from_ico = picture(ico, PICTURE, 4_000_000);
        let from_png = picture(png, PICTURE, 4_000_000);
        let smaller = picture(png, 300, 4_000_000);
        let too_large = picture(png, PICTURE + 1, 4_000_000);
        let corrupt = picture(b"not a picture", 300, 4_000_000);
        // SAFETY: pairs the CoInitializeEx above.
        unsafe { CoUninitialize() };
        let (_, w, h) = largest.unwrap();
        let from_ico = from_ico.unwrap();
        assert_eq!((from_ico.width, from_ico.height), (w, h));
        // Never made larger; made smaller when asked.
        assert_eq!(from_png.map(|i| (i.width, i.height)), Some((512, 512)));
        assert_eq!(smaller.map(|i| (i.width, i.height)), Some((300, 300)));
        assert!(too_large.is_none() && corrupt.is_none());
    }

    #[test]
    fn a_photograph_is_turned_as_its_camera_noted() {
        // Three across, two down:  1 2 3 / 4 5 6.
        let image = |w: u32, h: u32, v: &[u8]| IconImage {
            width: w,
            height: h,
            bgra: v.iter().flat_map(|&v| [v, 0, 0, 255]).collect(),
        };
        let all = image(3, 2, &[1, 2, 3, 4, 5, 6]);
        for (note, w, h, seen) in [
            (1, 3, 2, [1, 2, 3, 4, 5, 6]),
            (2, 3, 2, [3, 2, 1, 6, 5, 4]),
            (3, 3, 2, [6, 5, 4, 3, 2, 1]),
            (4, 3, 2, [4, 5, 6, 1, 2, 3]),
            (5, 2, 3, [1, 4, 2, 5, 3, 6]),
            // A phone held upright: a quarter turn clockwise.
            (6, 2, 3, [4, 1, 5, 2, 6, 3]),
            (7, 2, 3, [6, 3, 5, 2, 4, 1]),
            (8, 2, 3, [3, 6, 2, 5, 1, 4]),
        ] {
            let copy = image(3, 2, &[1, 2, 3, 4, 5, 6]);
            let got = turned(copy, note);
            assert_eq!((got.width, got.height), (w, h), "note {note}");
            assert_eq!(got.bgra, image(w, h, &seen).bgra, "note {note}");
        }
        assert_eq!(all.bgra.len(), 24);
    }

    #[test]
    fn native_a_photograph_with_a_note_is_read_upright() {
        use windows::Win32::Graphics::Imaging::GUID_ContainerFormatJpeg;
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
        // SAFETY: this test owns and balances its thread's COM.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let plain = encoded(&GUID_ContainerFormatJpeg).expect("Windows writes JPEG");
        // EXIF with one note, 274 = 6 (big-endian), after the file's first
        // two bytes, as cameras write it.
        let mut noted = plain[..2].to_vec();
        let exif: [u8; 32] = [
            b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0,
            0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0,
        ];
        noted.extend([0xFF, 0xE1, 0, exif.len() as u8 + 2]);
        noted.extend(exif);
        noted.extend(&plain[2..]);
        let as_stored = photo(&plain, 1600, 1_000_000);
        let upright = photo(&noted, 1600, 1_000_000);
        let small = photo(&noted, 32, 1_000_000);
        let too_large = photo(&noted, PHOTO + 1, 1_000_000);
        // SAFETY: pairs the CoInitializeEx above.
        unsafe { CoUninitialize() };
        assert_eq!(as_stored.map(|i| (i.width, i.height)), Some((64, 32)));
        let upright = upright.expect("read");
        assert_eq!((upright.width, upright.height), (32, 64));
        // Its left half, blue, is at its top now.
        let at = |x: usize, y: usize| &upright.bgra[(y * 32 + x) * 4..][..3];
        assert!(at(16, 8)[0] > 200 && at(16, 8)[2] < 60, "{:?}", at(16, 8));
        assert!(
            at(16, 56)[2] > 200 && at(16, 56)[0] < 60,
            "{:?}",
            at(16, 56)
        );
        assert_eq!(small.map(|i| (i.width, i.height)), Some((16, 32)));
        assert!(too_large.is_none());
    }

    /// A 64x32 picture, its left half blue and its right half red,
    /// written by Windows Imaging Component in `container`'s format; none
    /// when this PC has no encoder for it.
    fn encoded(container: &windows::core::GUID) -> Option<Vec<u8>> {
        use windows::Win32::Graphics::Imaging::{
            GUID_WICPixelFormat32bppBGRA, WICBitmapEncoderNoCache,
        };
        use windows::Win32::System::Com::{STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET};
        let (w, h) = (64u32, 32u32);
        let pixels: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                if i % w < w / 2 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                }
            })
            .collect();
        // SAFETY: every WIC object and buffer lives through the calls.
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let stream = SHCreateMemStream(None)?;
            let encoder = factory.CreateEncoder(container, std::ptr::null()).ok()?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
            let mut frame = None;
            let mut options = None;
            encoder.CreateNewFrame(&mut frame, &mut options).ok()?;
            let frame = frame?;
            frame.Initialize(options.as_ref()).ok()?;
            frame.SetSize(w, h).ok()?;
            let source = factory
                .CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGRA, w * 4, &pixels)
                .ok()?;
            frame.WriteSource(&source, std::ptr::null()).ok()?;
            frame.Commit().ok()?;
            encoder.Commit().ok()?;
            let mut stat = STATSTG::default();
            stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
            stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
            let mut bytes = vec![0u8; stat.cbSize as usize];
            let mut read = 0;
            stream
                .Read(
                    bytes.as_mut_ptr().cast(),
                    bytes.len() as u32,
                    Some(&mut read),
                )
                .ok()
                .ok()?;
            bytes.truncate(read as usize);
            Some(bytes)
        }
    }

    #[test]
    fn native_a_picture_is_read_in_every_format_windows_writes() {
        use windows::Win32::Graphics::Imaging::{
            GUID_ContainerFormatBmp, GUID_ContainerFormatHeif, GUID_ContainerFormatJpeg,
            GUID_ContainerFormatPng, GUID_ContainerFormatTiff, GUID_ContainerFormatWmp,
        };
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
        // SAFETY: this test owns and balances its thread's COM.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let every = [
            ("BMP", GUID_ContainerFormatBmp, true),
            ("PNG", GUID_ContainerFormatPng, true),
            ("JPEG", GUID_ContainerFormatJpeg, true),
            ("TIFF", GUID_ContainerFormatTiff, true),
            ("JPEG XR", GUID_ContainerFormatWmp, true),
            // With the HEIF extension only.
            ("HEIF", GUID_ContainerFormatHeif, false),
        ];
        let mut read = Vec::new();
        for (name, container, always) in every {
            let Some(bytes) = encoded(&container) else {
                assert!(!always, "{name}: not written");
                continue;
            };
            let image = picture(&bytes, PICTURE, 4_000_000);
            read.push((name, image));
        }
        // SAFETY: pairs the CoInitializeEx above.
        unsafe { CoUninitialize() };
        assert!(read.len() >= 5);
        for (name, image) in read {
            let image = image.unwrap_or_else(|| panic!("{name}: not read"));
            assert_eq!((image.width, image.height), (64, 32), "{name}");
            let px = |x: u32, y: u32| {
                let i = ((y * 64 + x) * 4) as usize;
                [image.bgra[i], image.bgra[i + 1], image.bgra[i + 2]]
            };
            let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) < 24);
            assert!(near(px(8, 16), [255, 0, 0]), "{name}: {:?}", px(8, 16));
            assert!(near(px(56, 16), [0, 0, 255]), "{name}: {:?}", px(56, 16));
        }
    }

    #[test]
    fn native_a_logo_fills_its_square_and_an_icon_is_made_smaller() {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
        // SAFETY: this test owns and balances its thread's COM.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let bytes = include_bytes!("../../../assets/icon-256.png");
        // Never larger by `decode`; filled by `decode_filling`.
        let kept = decode(bytes, 300, 1_000_000).map(|i| (i.width, i.height));
        let filled = decode_filling(bytes, 300, 1_000_000);
        let small = filled.as_ref().and_then(|i| smaller(i, 30));
        let none = filled.as_ref().and_then(|i| smaller(i, 301));
        // SAFETY: pairs the CoInitializeEx above.
        unsafe { CoUninitialize() };
        assert_eq!(kept, Some((256, 256)));
        assert_eq!(
            filled.as_ref().map(|i| (i.width, i.height)),
            Some((300, 300))
        );
        let small = small.unwrap();
        assert_eq!(
            (small.width, small.height, small.bgra.len()),
            (30, 30, 30 * 30 * 4)
        );
        // Premultiplied still: no colour over its alpha.
        assert!(small
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
        assert!(none.is_none());
    }
}
