//! `cargo xtask video <file> --out <folder> [--from <ms>] [--to <ms>]`:
//! every frame of a video as a picture, to study a reference frame by
//! frame (`04` S4's island, S6's themes). Read only: the video is opened
//! through Windows' own Media Foundation and nothing else is changed.
//!
//! Each frame between `--from` and `--to` (the whole video without them)
//! goes to `<folder>\f<index>-<ms>.bmp`, its time in whole milliseconds
//! from the start, and a line of `frames.csv` (index, milliseconds,
//! duration), so motion can be timed from the frames themselves.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use windows::core::HSTRING;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFMediaType, IMFSample, MFCreateAttributes, MFCreateMediaType,
    MFCreateSourceReaderFromURL, MFMediaType_Video, MFShutdown, MFStartup, MFVideoFormat_RGB32,
    MFSTARTUP_FULL, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

/// What the command line asked.
struct Ask {
    file: PathBuf,
    out: PathBuf,
    from: i64,
    to: i64,
}

fn ask(args: &[String]) -> Result<Ask, String> {
    let mut file = None;
    let mut out = None;
    let mut from = 0;
    let mut to = i64::MAX;
    let mut i = 0;
    while i < args.len() {
        let value = |i: usize| {
            args.get(i + 1)
                .cloned()
                .ok_or_else(|| format!("{} needs a value", args[i]))
        };
        match args[i].as_str() {
            "--out" => {
                out = Some(PathBuf::from(value(i)?));
                i += 1;
            }
            "--from" => {
                from = value(i)?.parse().map_err(|_| "--from: milliseconds")?;
                i += 1;
            }
            "--to" => {
                to = value(i)?.parse().map_err(|_| "--to: milliseconds")?;
                i += 1;
            }
            other => file = Some(PathBuf::from(other)),
        }
        i += 1;
    }
    Ok(Ask {
        file: file.ok_or("which video?")?,
        out: out.ok_or("--out <folder>")?,
        from,
        to,
    })
}

pub fn task_video(args: &[String]) -> Result<(), String> {
    let ask = ask(args)?;
    let file = fs::canonicalize(&ask.file).map_err(|e| format!("{}: {e}", ask.file.display()))?;
    fs::create_dir_all(&ask.out).map_err(|e| format!("{}: {e}", ask.out.display()))?;
    let mut csv = String::from("index,ms,duration_ms\n");
    let n = read(&file, ask.from, ask.to, |f| {
        if f.written == 0 {
            println!(
                "video: {} x {}, rows {} bytes apart ({} bytes a frame)",
                f.width,
                f.height,
                f.stride,
                f.bytes.len()
            );
        }
        let name = ask.out.join(format!("f{:04}-{:06}.bmp", f.index, f.ms));
        write_bmp(&name, f.width, f.height, &f.rows())?;
        csv.push_str(&format!("{},{},{}\n", f.index, f.ms, f.duration));
        Ok(())
    })
    .map_err(|e| format!("{}: {e}", file.display()))?;
    let _ = fs::write(ask.out.join("frames.csv"), csv);
    println!("video: {n} frames in {}", ask.out.display());
    Ok(())
}

/// Hands each frame of `file` to `each`: its width, height and pixels
/// (blue-green-red-unused, rows from the top down, nothing between).
pub fn each_frame(file: &Path, mut each: impl FnMut(u32, u32, Vec<u8>)) -> Result<(), String> {
    let file = fs::canonicalize(file).map_err(|e| e.to_string())?;
    read(&file, 0, i64::MAX, |f| {
        each(f.width as u32, f.height as u32, f.rows());
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// A decoded frame as Windows gives it.
struct Frame<'a> {
    width: usize,
    height: usize,
    /// Bytes between rows; negative: stored from its foot up.
    stride: i32,
    bytes: &'a [u8],
    index: usize,
    ms: i64,
    duration: i64,
    /// Frames handed on before this one.
    written: usize,
}

impl Frame<'_> {
    /// Its pixels, rows from the top down, nothing between.
    fn rows(&self) -> Vec<u8> {
        let row = self.width * 4;
        let mut pixels = Vec::with_capacity(row * self.height);
        for y in 0..self.height {
            let source = if self.stride < 0 {
                self.height - 1 - y
            } else {
                y
            };
            let at = source * self.stride.unsigned_abs() as usize;
            pixels.extend_from_slice(self.bytes.get(at..at + row).unwrap_or(&[]));
            pixels.resize(row * (y + 1), 0);
        }
        pixels
    }
}

/// Hands each frame of `file` from `from` to `to` (milliseconds) to
/// `each`; how many were.
#[allow(unsafe_code)]
fn read(
    file: &Path,
    from: i64,
    to: i64,
    mut each: impl FnMut(Frame) -> std::io::Result<()>,
) -> windows::core::Result<usize> {
    // SAFETY: COM and Media Foundation started on this thread and ended
    // before it returns; every pointer read is the locked buffer's, for
    // its length.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let mut attributes: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
        // Decoded and turned into 32-bit pictures by Windows.
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let path = HSTRING::from(file.to_string_lossy().trim_start_matches(r"\\?\"));
        let reader = MFCreateSourceReaderFromURL(&path, &attributes)?;
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let wanted: IMFMediaType = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        reader.SetCurrentMediaType(stream, None, &wanted)?;
        let current = reader.GetCurrentMediaType(stream)?;
        let size = current.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (width, height) = ((size >> 32) as usize, (size & 0xFFFF_FFFF) as usize);
        // A negative stride is a picture stored from its foot up.
        let default = current
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .ok()
            .map(|s| s as i32);
        let mut index = 0usize;
        let mut written = 0usize;
        loop {
            let mut flags = 0u32;
            let mut time = 0i64;
            let mut sample: Option<IMFSample> = None;
            reader.ReadSample(
                stream,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
            let Some(sample) = sample else {
                continue;
            };
            index += 1;
            let ms = time / 10_000;
            if ms < from || ms > to {
                continue;
            }
            let duration = sample.GetSampleDuration().unwrap_or(0) / 10_000;
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut data = std::ptr::null_mut();
            let mut length = 0u32;
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let bytes = std::slice::from_raw_parts(data, length as usize).to_vec();
            buffer.Unlock()?;
            let stride = row_pitch(bytes.len(), width, height, default);
            each(Frame {
                width,
                height,
                stride,
                bytes: &bytes,
                index,
                ms,
                duration,
                written,
            })
            .map_err(|e| windows::core::Error::new(windows::core::HRESULT(-1), e.to_string()))?;
            written += 1;
        }
        drop(reader);
        let _ = MFShutdown();
        Ok(written)
    }
}

/// How far apart a decoded picture's rows are, in bytes (negative: stored
/// from its foot up). Windows' default stride says it when it is given;
/// it is not always, and a decoder pads the rows of a width that is not a
/// multiple of 16 (a 1080-wide video's rows are 1088 pixels apart), so
/// without it the frame's length over its rows does.
fn row_pitch(length: usize, width: usize, height: usize, default: Option<i32>) -> i32 {
    let tight = width * 4;
    let measured = (height > 0 && length.is_multiple_of(height) && length / height >= tight)
        .then(|| length / height);
    match (default, measured) {
        // A default that the frame's length does not bear out is not it.
        (Some(s), Some(m)) if s.unsigned_abs() as usize != m && length != tight * height => {
            m as i32 * s.signum()
        }
        (Some(s), _) => s,
        (None, Some(m)) => m as i32,
        (None, None) => tight as i32,
    }
}

/// `pixels` (blue-green-red-unused, rows from the top down) as a 32-bit
/// BMP.
fn write_bmp(path: &Path, width: usize, height: usize, pixels: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(path)?;
    let image = pixels.len() as u32;
    f.write_all(b"BM")?;
    f.write_all(&(54 + image).to_le_bytes())?;
    f.write_all(&0u32.to_le_bytes())?;
    f.write_all(&54u32.to_le_bytes())?;
    f.write_all(&40u32.to_le_bytes())?;
    f.write_all(&(width as i32).to_le_bytes())?;
    // A negative height: rows from the top down.
    f.write_all(&(-(height as i32)).to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&32u16.to_le_bytes())?;
    f.write_all(&[0u8; 24])?;
    f.write_all(pixels)
}

#[cfg(test)]
mod tests {
    use super::row_pitch;

    #[test]
    fn a_padded_row_is_read_at_its_real_length() {
        // 1080 pixels wide, rows padded to 1088, 1920 rows.
        let padded = 1088 * 4 * 1920;
        assert_eq!(row_pitch(padded, 1080, 1920, None), 1088 * 4);
        // A default stride of the tight width is not believed then.
        assert_eq!(row_pitch(padded, 1080, 1920, Some(1080 * 4)), 1088 * 4);
        assert_eq!(row_pitch(padded, 1080, 1920, Some(-1080 * 4)), -1088 * 4);
        // Unpadded: the tight width, or the default as given.
        let tight = 1920 * 4 * 1080;
        assert_eq!(row_pitch(tight, 1920, 1080, None), 1920 * 4);
        assert_eq!(row_pitch(tight, 1920, 1080, Some(-1920 * 4)), -1920 * 4);
    }
}
