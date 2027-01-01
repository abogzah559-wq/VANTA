//! A part cut out of a video (`05` C6): what is between two moments of it,
//! in a file of its own. It is copied as it is from a key frame on. Where it
//! is to begin between two of them, the pictures up to the next one are
//! decoded and encoded again, in the codec of the rest: a second or two,
//! however long the part is.

use super::encoder::{manager, Encoder, Plan};
use super::{fail, samples, screens, texture, Bell};
use crate::codec::{Codec, Rate, Video};
use crate::film;
use crate::movie::{Again, Movie};
use crate::mp4::Colour;
use crate::proof::Look;
use crate::protocol::Trim;
use crate::stream::bad;
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{Result, HSTRING};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

/// Pictures the encoder may have at once, and the ones there are for it.
const WAITING: usize = 4;
const ROOM: usize = WAITING + 4;

/// How long an encoder may think about nothing.
const PATIENCE: Duration = Duration::from_secs(5);

/// Better than what is recorded, for pictures that were encoded once: they
/// are few.
const AGAIN: Rate = Rate::Quality(19);

/// Writes the part; the thread has COM and Media Foundation ready. `false`:
/// it begins at the key frame before the moment asked for, as Windows cannot
/// decode this video here, or no encoder makes one like it, or a quick cut
/// was asked for.
pub fn trim(ask: &Trim) -> io::Result<bool> {
    trim_on(ask, &|| screens::named("")?.device())
}

/// What pictures are made again on.
type Device<'a> = &'a dyn Fn() -> Result<(ID3D11Device, ID3D11DeviceContext)>;

fn trim_on(ask: &Trim, device: Device) -> io::Result<bool> {
    let mut movie = Movie::open(File::open(&ask.file)?)?;
    let until = ask.until.min(movie.long());
    let first = movie.picture_at(ask.from);
    if until <= first {
        return Err(bad("there is nothing between the two moments"));
    }
    let before = movie.key_before(first);
    let (mut from, mut again) = (before, Vec::new());
    if ask.exact && first != before {
        let to = movie.key_after(first).unwrap_or(until).min(until);
        if let Ok(made) = edge(&ask.file, &movie, (before, first, to), device) {
            (from, again) = (first, made);
        }
    }
    let (video, audio) = (movie.video().clone(), movie.audio().to_vec());
    let long = movie.bytes(from, until);
    let what = (movie.form(), &video, &audio[..]);
    film::make(&ask.to, what, long, |out| {
        movie.copy(from, until, again, out)
    })?;
    Ok(from == first)
}

/// The pictures from `first` until `to` encoded again; `before` is the key
/// frame they are made of.
fn edge(
    file: &Path,
    movie: &Movie<File>,
    (before, first, to): (i64, i64, i64),
    device: Device,
) -> Result<Vec<Again>> {
    let video = movie.video();
    let (w, h) = (video.width, video.height);
    let deep = matches!(video.colour, Colour::Hdr(_));
    let times = movie.pictures_in(before, to);
    let gaps = times.windows(2).map(|t| t[1] - t[0]);
    let each = gaps.min().unwrap_or(166_667).max(1);
    let plan = Plan {
        video: Video {
            codec: video.codec,
            rate: AGAIN,
            hdr: deep,
            ..Video::default()
        },
        size: (w, h),
        fps: ((10_000_000 + each / 2) / each).clamp(1, 240) as u32,
        after: None,
    };
    let (device, ctx) = device()?;
    let bell = Arc::new(Bell::new()?);
    let mut encoder = match Encoder::on_the_card(&device, &ctx, &plan, &bell) {
        Ok(e) if (e.codec, e.deep) == (video.codec, deep) => e,
        _ if video.codec == Codec::H264 => Encoder::software(&device, &ctx, &plan, &bell)?,
        _ => return Err(fail("no encoder makes such a video here")),
    };
    let format = if deep {
        DXGI_FORMAT_P010
    } else {
        DXGI_FORMAT_NV12
    };
    let bind = D3D11_BIND_RENDER_TARGET.0 as u32;
    let room = (0..ROOM).map(|_| texture(&device, w, h, format, bind));
    let room = room.collect::<Result<Vec<_>>>()?;
    // Without a graphics card for it, by the processor.
    let mut film = Decoded::open(file, Some(&device), before, deep)
        .or_else(|_| Decoded::open(file, None, before, deep))?;
    let mut made: Vec<(bool, Vec<u8>)> = Vec::new();
    let mut given = 0;
    let wanted: Vec<i64> = times.iter().copied().filter(|t| *t >= first).collect();
    for time in &wanted {
        let picture = film.at(*time, each / 2)?;
        let end = Instant::now() + PATIENCE;
        while !encoder.wants()? || given - made.len() >= WAITING {
            encoder.hand(&mut |p| made.push((p.key, p.data)))?;
            if given - made.len() < WAITING && encoder.wants()? {
                break;
            }
            if Instant::now() > end {
                return Err(fail("the encoder does not answer"));
            }
            bell.wait(Duration::from_millis(100));
        }
        let to = &room[given % ROOM];
        film.copy(&picture, &ctx, to, (w, h))?;
        encoder.input(to, (*time, each), given == 0)?;
        given += 1;
    }
    encoder.drain()?;
    let end = Instant::now() + PATIENCE;
    loop {
        encoder.hand(&mut |p| made.push((p.key, p.data)))?;
        if made.len() >= given {
            break;
        }
        if Instant::now() > end {
            return Err(fail("the encoder kept pictures to itself"));
        }
        bell.wait(Duration::from_millis(20));
    }
    if !made.first().is_some_and(|(key, _)| *key) {
        return Err(fail("the encoder began with no key frame"));
    }
    // Each comes out in its turn: none is made of a later one.
    let made = wanted.into_iter().zip(made);
    Ok(made.map(|(time, (key, data))| (time, key, data)).collect())
}

/// A video as Windows decodes it, one picture after the other.
pub(super) struct Decoded {
    reader: IMFSourceReader,
    deep: bool,
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

impl Decoded {
    /// On this card where it can, from the key frame at `from` on.
    pub(super) fn open(
        file: &Path,
        device: Option<&ID3D11Device>,
        from: i64,
        deep: bool,
    ) -> Result<Self> {
        // SAFETY: Media Foundation objects made and used here.
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 2)?;
            let attributes = attributes.ok_or_else(|| fail("no attributes"))?;
            if let Some(device) = device {
                attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager(device)?)?;
                attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            }
            let url = HSTRING::from(file.as_os_str());
            let reader = MFCreateSourceReaderFromURL(&url, &attributes)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            let kind = MFCreateMediaType()?;
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            let format = if deep {
                MFVideoFormat_P010
            } else {
                MFVideoFormat_NV12
            };
            kind.SetGUID(&MF_MT_SUBTYPE, &format)?;
            reader.SetCurrentMediaType(VIDEO, None, &kind)?;
            if from > 0 {
                let at = PROPVARIANT::from(from);
                reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &at)?;
            }
            Ok(Self { reader, deep })
        }
    }

    /// The picture shown at `time`, which is no earlier than the last one;
    /// files count their times each in its own way: within `near` of it.
    pub(super) fn at(&mut self, time: i64, near: i64) -> Result<IMFSample> {
        loop {
            let (mut flags, mut at, mut sample) = (0, 0, None);
            // SAFETY: a live reader; the out pointers outlive the call.
            unsafe {
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut at),
                    Some(&mut sample),
                )?;
            }
            match sample {
                Some(sample) if (at - time).abs() <= near => return Ok(sample),
                Some(_) if at > time => return Err(fail("a picture is missing")),
                None if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 => {
                    return Err(fail("the video ended early"));
                }
                _ => {}
            }
        }
    }

    /// How wide its pictures are, and how high.
    fn size(&self) -> Result<(usize, usize)> {
        // SAFETY: a live reader.
        let size = unsafe {
            self.reader
                .GetCurrentMediaType(VIDEO)?
                .GetUINT64(&MF_MT_FRAME_SIZE)?
        };
        Ok(((size >> 32) as usize, (size & 0xFFFF_FFFF) as usize))
    }

    /// How a picture looks, which is `size`.
    pub(super) fn look(&self, picture: &IMFSample, (w, h): (u32, u32)) -> Result<Look> {
        let (wide, _) = self.size()?;
        let each = if self.deep { 2 } else { 1 };
        let lines = (w as usize * each, h as usize);
        // One that is on the card is copied out of it.
        let px = samples::lines(picture, (wide * each) as isize, lines, |y| y)?;
        // Black is 16 of 255, and 64 of 1023, which are in the upper bits.
        Ok(if self.deep {
            let light = px.as_chunks::<2>().0.iter();
            Look::of(light.map(|b| u16::from_le_bytes(*b) >> 6), 96)
        } else {
            Look::of(px.iter().map(|b| u16::from(*b)), 24)
        })
    }

    /// Puts a picture into `to`, which is `size`; a decoder's own may be a
    /// little larger, on the right and below.
    fn copy(
        &self,
        picture: &IMFSample,
        ctx: &ID3D11DeviceContext,
        to: &ID3D11Texture2D,
        (w, h): (u32, u32),
    ) -> Result<()> {
        if let Some((from, i)) = samples::on_card(picture)? {
            let all = D3D11_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: w,
                bottom: h,
                back: 1,
            };
            // SAFETY: two live textures; the box lies in both.
            unsafe { ctx.CopySubresourceRegion(to, 0, 0, 0, 0, &from, i, Some(&all)) };
            return Ok(());
        }
        let (wide, rows) = self.size()?;
        let each = if self.deep { 2 } else { 1 };
        let (long, h) = (w as usize * each, h as usize);
        // The colours are after all the lines there are.
        let line = |y| if y < h { y } else { rows + y - h };
        let px = samples::lines(picture, (wide * each) as isize, (long, h * 3 / 2), line)?;
        // SAFETY: the pixels are exactly the texture's.
        unsafe { ctx.UpdateSubresource(to, 0, None, px.as_ptr().cast(), long as u32, 0) };
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::encoder::tests::start;
    use super::super::on_the_processor;
    use super::*;
    use crate::film::{Form, Takes};
    use crate::mp4::VideoParams;
    use std::path::PathBuf;

    pub const SIZE: (u32, u32) = (640, 368);
    const FPS: i64 = 30;
    /// 100 ns.
    const EACH: i64 = 333_333;

    /// The brightness of the picture number `n`: each is told by it.
    fn shade(n: usize) -> u8 {
        20 + (n % 50) as u8 * 4
    }

    /// A video of `count` even pictures, each of its own shade, a key frame
    /// every second.
    pub fn film(path: &Path, form: Form, count: usize, software: bool) -> Option<()> {
        film_of(path, form, count, software, shade)
    }

    /// The same, in these shades.
    pub fn film_of(
        path: &Path,
        form: Form,
        count: usize,
        software: bool,
        shade: impl Fn(usize) -> u8,
    ) -> Option<()> {
        let (device, ctx) = if software {
            on_the_processor()
        } else {
            screens::named("").ok()?.device().ok()?
        };
        let bell = Arc::new(Bell::new().ok()?);
        let plan = Plan {
            video: Video::default(),
            size: SIZE,
            fps: FPS as u32,
            after: None,
        };
        let mut encoder = if software {
            Encoder::software(&device, &ctx, &plan, &bell).ok()?
        } else {
            let e = Encoder::on_the_card(&device, &ctx, &plan, &bell).ok()?;
            (e.codec == Codec::H264).then_some(e)?
        };
        let (w, h) = SIZE;
        let bind = D3D11_BIND_RENDER_TARGET.0 as u32;
        let room = (0..ROOM).map(|_| texture(&device, w, h, DXGI_FORMAT_NV12, bind).unwrap());
        let room: Vec<_> = room.collect();
        let mut packets = Vec::new();
        for n in 0..count {
            let end = Instant::now() + PATIENCE;
            while !encoder.wants().unwrap() || n - packets.len() >= WAITING {
                encoder.hand(&mut |p| packets.push(p)).unwrap();
                assert!(Instant::now() < end);
                bell.wait(Duration::from_millis(5));
            }
            let mut px = vec![shade(n); (w * h) as usize];
            px.resize((w * h * 3 / 2) as usize, 128);
            // SAFETY: the pixels are exactly the texture's.
            unsafe {
                ctx.UpdateSubresource(&room[n % ROOM], 0, None, px.as_ptr().cast(), w, 0);
            }
            let (time, key) = (n as i64 * EACH, n % FPS as usize == 0);
            encoder.input(&room[n % ROOM], (time, EACH), key).unwrap();
        }
        encoder.drain().unwrap();
        let end = Instant::now() + PATIENCE;
        while packets.len() < count {
            encoder.hand(&mut |p| packets.push(p)).unwrap();
            assert!(Instant::now() < end, "{} of {count}", packets.len());
            bell.wait(Duration::from_millis(5));
        }
        let video = VideoParams {
            width: w,
            height: h,
            codec: Codec::H264,
            colour: Colour::Sdr,
        };
        film::make(path, (form, &video, &[]), 0, |out: &mut dyn Takes| {
            (packets.iter().zip(0..)).try_for_each(|(p, n)| out.video(5 + n * EACH, p.key, &p.data))
        })
        .unwrap();
        Some(())
    }

    /// The brightness of each picture as Windows' player shows it.
    fn shades(path: &Path) -> Vec<f64> {
        let mut out = Vec::new();
        // SAFETY: Media Foundation objects made and used here; the buffer
        // is read while it is locked.
        unsafe {
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None);
            let reader = reader.unwrap();
            let kind = MFCreateMediaType().unwrap();
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
            kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).unwrap();
            reader.SetCurrentMediaType(VIDEO, None, &kind).unwrap();
            loop {
                let (mut flags, mut sample) = (0, None);
                reader
                    .ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))
                    .unwrap();
                if let Some(sample) = sample {
                    let buffer = sample.ConvertToContiguousBuffer().unwrap();
                    let (mut at, mut long) = (std::ptr::null_mut(), 0);
                    buffer.Lock(&mut at, None, Some(&mut long)).unwrap();
                    let all = std::slice::from_raw_parts(at, long as usize);
                    let luma = &all[..(SIZE.0 * SIZE.1) as usize];
                    let sum: u64 = luma.iter().map(|v| u64::from(*v)).sum();
                    out.push(sum as f64 / luma.len() as f64);
                    buffer.Unlock().unwrap();
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return out;
                }
            }
        }
    }

    fn are(got: &[f64], numbers: std::ops::Range<usize>) {
        assert_eq!(got.len(), numbers.len(), "{got:?}");
        for (got, n) in got.iter().zip(numbers) {
            let right = f64::from(shade(n));
            assert!((got - right).abs() < 1.9, "{n}: {got} for {right}");
        }
    }

    pub struct Files(PathBuf);

    impl Files {
        pub fn new(name: &str) -> Self {
            let name = format!("vanta-trim-{}-{name}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        pub fn at(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn ask(file: &Path, to: PathBuf, numbers: (i64, i64), exact: bool) -> Trim {
        Trim {
            file: file.to_path_buf(),
            to,
            // In the middle of the first picture and of the last.
            from: numbers.0 * EACH + EACH / 2,
            until: numbers.1 * EACH - EACH / 2,
            exact,
        }
    }

    /// Whoever encoded it: the pictures made again are another encoder's
    /// than the rest (here the graphics card's, where it has one).
    #[test]
    fn a_part_begins_at_the_very_picture_asked_for() {
        start();
        let files = Files::new("exact");
        for (form, software) in [(Form::Mp4, true), (Form::Mkv, true), (Form::Mp4, false)] {
            let name = format!("{}-{software}", form.word());
            let whole = files.at(&format!("{name}.{}", form.word()));
            let Some(()) = film(&whole, form, 100, software) else {
                continue;
            };
            let part = files.at(&format!("{name}-part.{}", form.word()));
            assert!(trim(&ask(&whole, part.clone(), (38, 75), true)).unwrap());
            are(&shades(&part), 38..75);
            // Shorter than from one key frame to the next.
            let short = files.at(&format!("{name}-short.{}", form.word()));
            assert!(trim(&ask(&whole, short.clone(), (38, 44), true)).unwrap());
            are(&shades(&short), 38..44);
            // A part of a part.
            let less = files.at(&format!("{name}-less.{}", form.word()));
            assert!(trim(&ask(&part, less.clone(), (10, 30), true)).unwrap());
            are(&shades(&less), 48..68);
            // A quick one begins at the key frame before.
            let quick = files.at(&format!("{name}-quick.{}", form.word()));
            assert!(!trim(&ask(&whole, quick.clone(), (38, 75), false)).unwrap());
            are(&shades(&quick), 30..75);
        }
    }

    /// On a PC without a graphics card it can use.
    #[test]
    fn the_processor_alone_makes_the_pictures_again() {
        start();
        let files = Files::new("processor");
        let whole = files.at("whole.mp4");
        film(&whole, Form::Mp4, 60, true).unwrap();
        let part = files.at("part.mp4");
        let ask = ask(&whole, part.clone(), (38, 55), true);
        assert!(trim_on(&ask, &|| Ok(on_the_processor())).unwrap());
        are(&shades(&part), 38..55);
    }

    #[test]
    fn what_cannot_be_cut_leaves_no_file() {
        start();
        let files = Files::new("none");
        let whole = files.at("whole.mp4");
        let Some(()) = film(&whole, Form::Mp4, 40, true) else {
            return;
        };
        let part = files.at("part.mp4");
        assert!(trim(&ask(&whole, part.clone(), (20, 20), true)).is_err());
        assert!(trim(&ask(&files.at("no.mp4"), part.clone(), (1, 2), true)).is_err());
        assert!(!part.exists());
        // One that is there is not written over.
        std::fs::write(&part, b"mine").unwrap();
        assert!(trim(&ask(&whole, part.clone(), (2, 20), true)).is_err());
        assert_eq!(std::fs::read(&part).unwrap(), b"mine");
    }
}
