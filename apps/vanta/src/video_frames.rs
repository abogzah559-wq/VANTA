//! A video's frames one after another, for a theme made from it (`04` S6),
//! or a few from all along it, for the gallery (`05` C8): read through
//! Windows' own Media Foundation, as large as the video, each handed over
//! while it is locked. Reads only.

// Media Foundation is COM: its calls need `unsafe`.
#![allow(unsafe_code)]

use std::path::Path;
use std::time::Duration;

use windows::core::{Result, GUID, HSTRING};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFMediaType, IMFSample, IMFSourceReader, MFCreateAttributes, MFCreateMediaType,
    MFCreateSourceReaderFromURL, MFMediaType_Video, MFShutdown, MFStartup, MFVideoArea,
    MFVideoFormat_RGB32, MFSTARTUP_LITE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
    MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MF_MT_VIDEO_ROTATION, MF_PD_DURATION,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READER_MEDIASOURCE, MF_VERSION,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

/// A frame, as the video stores it (its turn is not applied).
pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    /// Quarter turns clockwise it is shown with (a phone's video).
    pub turn: u8,
    /// When it shows, and how long the video is (nothing: not said).
    pub at: Duration,
    pub length: Duration,
    bytes: &'a [u8],
    /// Bytes between rows; negative: stored from its foot up.
    stride: i32,
    /// The buffer's rows.
    rows: usize,
}

impl Frame<'_> {
    /// Every `step`th pixel of every `step`th row, as red, green, blue and
    /// full, and how many across and down.
    pub fn pixels(&self, step: u32) -> (Vec<u8>, u32, u32) {
        let step = step.max(1) as usize;
        let (w, h) = (self.width as usize, self.height as usize);
        let (across, down) = (w.div_ceil(step), h.div_ceil(step));
        let mut out = Vec::with_capacity(across * down * 4);
        let pitch = self.stride.unsigned_abs() as usize;
        for y in (0..h).step_by(step) {
            let row = if self.stride < 0 {
                self.rows - 1 - y
            } else {
                y
            };
            let from = row * pitch;
            let row = self.bytes.get(from..from + w * 4).unwrap_or(&[]);
            for p in row.as_chunks::<4>().0.iter().step_by(step) {
                out.extend([p[2], p[1], p[0], 255]);
            }
            // A frame cut short is black where it ends.
            out.resize((y / step + 1) * across * 4, 0);
        }
        (out, across as u32, down as u32)
    }

    /// The frame `width` pixels wide at most, each the middle of those it
    /// stands for, as blue, green, red and full; how many across and down.
    pub fn small(&self, width: u32) -> (Vec<u8>, u32, u32) {
        let (w, h) = (self.width as usize, self.height as usize);
        let across = (width.max(1) as usize).min(w.max(1));
        let down = (h * across).div_ceil(w.max(1)).max(1);
        let pitch = self.stride.unsigned_abs() as usize;
        let mut out = Vec::with_capacity(across * down * 4);
        let mut sums = vec![[0u32; 4]; across];
        for y in 0..down {
            let rows = y * h / down..((y + 1) * h / down).max(y * h / down + 1);
            sums.fill([0; 4]);
            for row in rows {
                let at = if self.stride < 0 {
                    self.rows.saturating_sub(row + 1)
                } else {
                    row
                };
                let bytes = self.bytes.get(at * pitch..at * pitch + w * 4);
                let pixels = bytes.unwrap_or_default().as_chunks::<4>().0;
                for (x, p) in pixels.iter().enumerate() {
                    let sum = &mut sums[x * across / w];
                    for (s, v) in sum.iter_mut().zip([p[0], p[1], p[2], 1]) {
                        *s += u32::from(v);
                    }
                }
            }
            for [b, g, r, n] in &sums {
                let n = (*n).max(1);
                out.extend([b / n, g / n, r / n].map(|v| v as u8));
                out.push(255);
            }
        }
        (out, across as u32, down as u32)
    }
}

/// Hands each frame of `file` to `each` until it says to stop (false).
pub fn each(file: &Path, each: impl FnMut(&Frame) -> bool) -> Result<()> {
    with_com(|| read(file, None, each))
}

/// Hands `each` so many frames of `file` from all along it, in order: at
/// the middle of each of so many parts of it, the key frame before. Until
/// it says to stop.
pub fn along(file: &Path, many: u32, each: impl FnMut(&Frame) -> bool) -> Result<()> {
    with_com(|| read(file, Some(many.max(1)), each))
}

fn with_com(read: impl FnOnce() -> Result<()>) -> Result<()> {
    // SAFETY: COM and Media Foundation are started for this call and
    // stopped after it, each only when its start succeeded.
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let done = MFStartup(MF_VERSION, MFSTARTUP_LITE).and_then(|()| {
            let done = read();
            let _ = MFShutdown();
            done
        });
        if com {
            CoUninitialize();
        }
        done
    }
}

/// How a stream's pictures lie in their buffers.
struct Lies {
    width: u32,
    height: u32,
    rows: usize,
    stride: Option<i32>,
}

/// The reader of `file`, its pictures turned into 32-bit ones by Windows:
/// by its plain conversion, else (a 10-bit video) by its video processor.
fn opened(file: &Path) -> Result<IMFSourceReader> {
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let open = |processing: &windows::core::GUID| -> Result<IMFSourceReader> {
        // SAFETY: plain calls on objects this closure owns.
        unsafe {
            let mut attributes: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
            attributes.SetUINT32(processing, 1)?;
            let reader =
                MFCreateSourceReaderFromURL(&HSTRING::from(file.as_os_str()), &attributes)?;
            let wanted: IMFMediaType = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(stream, None, &wanted)?;
            Ok(reader)
        }
    };
    open(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING)
        .or_else(|_| open(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING))
}

/// The part of its pictures a stream of `kind` means to show, when it says.
fn aperture(kind: &IMFMediaType) -> Option<(u32, u32)> {
    let mut area = MFVideoArea::default();
    // SAFETY: the blob is written into `area`, plain data, for its size.
    let got = unsafe {
        let bytes =
            std::slice::from_raw_parts_mut((&raw mut area).cast::<u8>(), size_of::<MFVideoArea>());
        kind.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None)
    };
    let (w, h) = (area.Area.cx, area.Area.cy);
    // One that starts elsewhere than the corner is left whole.
    let corner = area.OffsetX.value == 0 && area.OffsetY.value == 0;
    (got.is_ok() && corner && w > 0 && h > 0).then_some((w as u32, h as u32))
}

fn size_of_type(kind: &IMFMediaType) -> Result<(u32, u32)> {
    // SAFETY: a plain read.
    let size = unsafe { kind.GetUINT64(&MF_MT_FRAME_SIZE)? };
    Ok(((size >> 32) as u32, size as u32))
}

/// How the pictures lie now, `shown` being what the file says it shows.
fn lies(reader: &IMFSourceReader, shown: (u32, u32)) -> Result<Lies> {
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    // SAFETY: plain reads.
    let current = unsafe { reader.GetCurrentMediaType(stream)? };
    let (w, h) = size_of_type(&current)?;
    let (sw, sh) = aperture(&current).unwrap_or(shown);
    Ok(Lies {
        width: sw.clamp(1, w.max(1)),
        height: sh.clamp(1, h.max(1)),
        rows: h as usize,
        // SAFETY: a plain read.
        stride: unsafe { current.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
            .ok()
            .map(|s| s as i32),
    })
}

/// Every frame, or `many` from all along it.
fn read(file: &Path, many: Option<u32>, mut each: impl FnMut(&Frame) -> bool) -> Result<()> {
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let reader = opened(file)?;
    // SAFETY: plain reads of the file's own words about itself.
    let (native, turn, length) = unsafe {
        let native = reader.GetNativeMediaType(stream, 0)?;
        // How far its pictures are turned from how they show; the other
        // way round the clock from how they are to be turned.
        let turn = native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) / 90 % 4;
        let length = reader
            .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
            .ok()
            .and_then(|v| u64::try_from(&v).ok())
            .unwrap_or(0);
        (native, turn as u8, length)
    };
    let ticks = |t: u64| Duration::from_nanos(t.saturating_mul(100));
    let shown = match aperture(&native) {
        Some(size) => size,
        None => size_of_type(&native)?,
    };
    let mut lie = lies(&reader, shown)?;
    let (mut next, mut seek) = (0, true);
    loop {
        if let (Some(many), true) = (many, seek) {
            if next == many {
                return Ok(());
            }
            let part = i64::try_from(length / u64::from(many)).unwrap_or(0);
            let to = PROPVARIANT::from(part * i64::from(next) + part / 2);
            // SAFETY: the null format counts in 100 ns, as `to` does.
            unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &to)? };
            next += 1;
            seek = false;
        }
        let mut flags = 0u32;
        let mut time = 0i64;
        let mut sample: Option<IMFSample> = None;
        // SAFETY: every pointer is a local of this turn.
        unsafe {
            reader.ReadSample(
                stream,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
        }
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            lie = lies(&reader, shown)?;
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(());
        }
        let Some(sample) = sample else {
            continue;
        };
        // SAFETY: the buffer's bytes are read while it is locked, for the
        // length it gives.
        let goes_on = unsafe {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut data = std::ptr::null_mut();
            let mut size = 0u32;
            buffer.Lock(&mut data, None, Some(&mut size))?;
            let bytes = std::slice::from_raw_parts(data, size as usize);
            let tight = lie.width as usize * 4;
            let goes_on = each(&Frame {
                width: lie.width,
                height: lie.height,
                turn,
                at: ticks(u64::try_from(time).unwrap_or(0)),
                length: ticks(length),
                bytes,
                stride: pitch(bytes.len(), tight, lie.rows, lie.stride),
                rows: lie.rows,
            });
            buffer.Unlock()?;
            goes_on
        };
        if !goes_on {
            return Ok(());
        }
        seek = true;
    }
}

/// How far apart a picture's rows are, in bytes (negative: stored from its
/// foot up). Windows' default says it when it is given; it is not always,
/// and a decoder may pad the rows, so without it (or where the frame's
/// length does not bear it out) the length over the rows does.
fn pitch(length: usize, tight: usize, rows: usize, default: Option<i32>) -> i32 {
    let measured =
        (rows > 0 && length.is_multiple_of(rows) && length / rows >= tight).then(|| length / rows);
    match (default, measured) {
        (Some(s), Some(m)) if s.unsigned_abs() as usize != m => m as i32 * s.signum(),
        (Some(s), _) => s,
        (None, Some(m)) => m as i32,
        (None, None) => tight as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_padded_row_is_read_at_its_real_length() {
        let tight = 1080 * 4;
        let padded = 1088 * 4;
        assert_eq!(pitch(padded * 1920, tight, 1920, None), padded as i32);
        assert_eq!(
            pitch(padded * 1920, tight, 1920, Some(-(tight as i32))),
            -(padded as i32)
        );
        assert_eq!(pitch(tight * 1920, tight, 1920, Some(tight as i32)), 4320);
        // A length that is no whole number of rows says nothing.
        assert_eq!(pitch(tight * 1920 + 1, tight, 1920, None), 4320);
    }

    #[test]
    fn a_frame_is_given_from_its_top_every_so_many_pixels() {
        // 3 x 2, padded to 4, stored from its foot up.
        let row = |v: u8| -> Vec<u8> { (0..4).flat_map(|x| [v, x, 7, 0]).collect() };
        let bytes: Vec<u8> = [row(20), row(10)].concat();
        let frame = Frame {
            width: 3,
            height: 2,
            turn: 0,
            at: Duration::ZERO,
            length: Duration::ZERO,
            bytes: &bytes,
            stride: -16,
            rows: 2,
        };
        let (all, w, h) = frame.pixels(1);
        assert_eq!((w, h), (3, 2));
        assert_eq!(all[..4], [7, 0, 10, 255]);
        assert_eq!(all[8..12], [7, 2, 10, 255]);
        assert_eq!(all[12..16], [7, 0, 20, 255]);
        let (some, w, h) = frame.pixels(2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(some, [7, 0, 10, 255, 7, 2, 10, 255]);
        // Made small, each pixel is the middle of those it stands for: the
        // first two columns, then the third.
        let (small, w, h) = frame.small(2);
        assert_eq!((w, h), (2, 2));
        assert_eq!(small[..8], [10, 0, 7, 255, 10, 2, 7, 255]);
        assert_eq!(small[8..], [20, 0, 7, 255, 20, 2, 7, 255]);
        let (one, w, h) = frame.small(1);
        assert_eq!((w, h, one), (1, 1, vec![15, 1, 7, 255]));
        // One cut short is black past its end.
        let cut = Frame {
            bytes: &bytes[..16],
            ..frame
        };
        let (all, ..) = cut.pixels(1);
        assert_eq!(all.len(), 3 * 2 * 4);
        assert_eq!(all[..4], [0, 0, 0, 0]);
    }
}
