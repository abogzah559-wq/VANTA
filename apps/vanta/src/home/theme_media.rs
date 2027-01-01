//! The user's own picture or video made into a theme (`04` S6, "Add a
//! theme"): decoded by Windows, its luminance grid and its colours taken
//! from it (`vanta_core::theme`), so that what is drawn on it stays
//! legible as on VANTA's own.
//!
//! A picture is written again as a JPEG: any format Windows decodes then
//! shows everywhere, and what its camera noted (where it was taken) does
//! not travel with the theme. A video stays the file it is; every frame of
//! it is looked at, since any may be the lightest, and its first is the
//! theme's still. Run on a thread of its own: a long video takes a while,
//! says how far it is and stops when asked.

use std::io::Read;
use std::path::{Path, PathBuf};

use image::DynamicImage;
use vanta_core::theme::{self as core, Grid, Kind, Media, Theme};
use vanta_ui::widgets::picture::Pixels;

use crate::video_frames;

/// The pictures the file dialog offers.
pub const PICTURES: [&str; 13] = [
    "png", "jpg", "jpeg", "jpe", "jfif", "webp", "avif", "bmp", "gif", "heic", "heif", "tif",
    "tiff",
];
/// The videos, and what Windows' player is told each is.
const VIDEOS: [(&str, &str); 6] = [
    ("mp4", "video/mp4"),
    ("m4v", "video/mp4"),
    ("webm", "video/webm"),
    ("mov", "video/quicktime"),
    ("mkv", "video/x-matroska"),
    ("avi", "video/x-msvideo"),
];

/// A picture is kept at most this long, pixels: the largest a surface
/// shows of it when it is zoomed in on.
const PICTURE_SIDE: u32 = 2560;
/// A video's still, the same.
const STILL_SIDE: u32 = 1280;
/// The most pixels a picture may have: a large photograph's.
const MAX_PIXELS: u64 = 200_000_000;
/// A video's frames are looked at every so many pixels, this many along
/// their longer side at the least.
const LOOKED_AT: u32 = 640;
/// The picture's quality as a JPEG.
const QUALITY: u8 = 92;
/// The largest video a theme takes.
pub const VIDEO_MAX: u64 = super::theme::MEDIA_MAX;

/// Why a file made no theme.
#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    /// Windows can't read it as a picture or a video.
    Unread,
    /// A video larger than [`VIDEO_MAX`].
    TooLarge,
    /// The user stopped it.
    Stopped,
}

/// A theme made from a file, not saved yet.
#[derive(Debug)]
pub struct Made {
    pub theme: Theme,
    /// The still, a JPEG (a picture's media is its still).
    pub still: Vec<u8>,
    /// The video's own file.
    pub video: Option<PathBuf>,
    /// The still's pixels.
    pub pixels: Pixels,
}

/// The videos the file dialog offers.
pub fn videos() -> Vec<&'static str> {
    VIDEOS.iter().map(|(e, _)| *e).collect()
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

/// What Windows' player is told the video `file` is.
pub fn content_type(file: &str) -> &'static str {
    let extension = extension(Path::new(file));
    VIDEOS
        .iter()
        .find(|(e, _)| *e == extension)
        .map_or("video/mp4", |(_, t)| t)
}

/// Makes a theme of the picture or video in `path`, named after the file.
/// `step` hears how far it is (0 to 1) and says whether to go on.
pub fn read(path: &Path, step: &mut dyn FnMut(f32) -> bool) -> Result<Made, Fault> {
    let extension = extension(path);
    if VIDEOS.iter().any(|(e, _)| *e == extension) {
        video(path, step)
    } else {
        picture(path)
    }
}

/// A theme's name from its file's; what a file with no name gets is said
/// in the language in use.
fn name_of(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| core::named(&s.to_string_lossy()))
        .unwrap_or_else(|| crate::i18n::tr("My theme").to_owned())
}

fn theme(id: String, path: &Path, media: Media, still: &str, grid: Grid, rgba: &[u8]) -> Theme {
    Theme {
        id,
        name: [("en".to_owned(), name_of(path))].into(),
        media,
        still: still.to_owned(),
        focus: [0.5, 0.5],
        zoom: 1.0,
        vignette: 0.0,
        halftone: false,
        grid,
        colours: core::colours(rgba),
        credit: None,
    }
}

fn jpeg(picture: &DynamicImage) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, QUALITY);
    picture.to_rgb8().write_with_encoder(encoder).ok()?;
    Some(bytes)
}

/// What `still` shows, as it is read again: a JPEG's edges may be a little
/// lighter than what it was made from, and the scrim must know.
fn as_shown(still: &[u8]) -> Result<image::RgbaImage, Fault> {
    image::load_from_memory(still)
        .map(|p| p.to_rgba8())
        .map_err(|_| Fault::Unread)
}

/// `picture`'s pixels for the compositor (it has nothing clear in it).
fn pixels(picture: &image::RgbaImage) -> Pixels {
    let bgra = picture
        .pixels()
        .flat_map(|p| [p[2], p[1], p[0], 255])
        .collect();
    Pixels {
        width: picture.width(),
        height: picture.height(),
        bgra,
    }
}

fn picture(path: &Path) -> Result<Made, Fault> {
    let bytes = std::fs::read(path).map_err(|_| Fault::Unread)?;
    let mut number = core::Number::default();
    number.take(&bytes);
    let _com = crate::desktop_icons::Com::new();
    let picture = decoded(&bytes).ok_or(Fault::Unread)?;
    let still = jpeg(&picture).ok_or(Fault::Unread)?;
    let rgba = as_shown(&still)?;
    let (width, height) = rgba.dimensions();
    let file = "picture.jpg";
    let media = Media {
        file: file.to_owned(),
        kind: Kind::Image,
        width,
        height,
    };
    let grid = core::grid(rgba.as_raw(), width, height);
    Ok(Made {
        theme: theme(number.id(), path, media, file, grid, rgba.as_raw()),
        still,
        video: None,
        pixels: pixels(&rgba),
    })
}

/// The picture in `bytes`, upright, on black where it is clear: read by
/// Windows, or, where a codec is missing (WebP without its extension), by
/// VANTA.
fn decoded(bytes: &[u8]) -> Option<DynamicImage> {
    if let Some(image) = vanta_shell::imagery::photo(bytes, PICTURE_SIDE, MAX_PIXELS) {
        // Premultiplied: a clear pixel is black already.
        let rgb = image
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        return image::RgbImage::from_raw(image.width, image.height, rgb)
            .map(DynamicImage::ImageRgb8);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(32_768);
    limits.max_image_height = Some(32_768);
    limits.max_alloc = Some(MAX_PIXELS * 4);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let note = image::ImageDecoder::orientation(&mut decoder).ok();
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(note) = note {
        picture.apply_orientation(note);
    }
    if picture.width().max(picture.height()) > PICTURE_SIDE {
        picture = picture.resize(
            PICTURE_SIDE,
            PICTURE_SIDE,
            image::imageops::FilterType::Triangle,
        );
    }
    let mut rgba = picture.to_rgba8();
    for p in rgba.pixels_mut() {
        let a = u16::from(p[3]);
        for c in 0..3 {
            p[c] = ((u16::from(p[c]) * a + 127) / 255) as u8;
        }
        p[3] = 255;
    }
    Some(DynamicImage::ImageRgba8(rgba))
}

fn video(path: &Path, step: &mut dyn FnMut(f32) -> bool) -> Result<Made, Fault> {
    let length = std::fs::metadata(path).map_err(|_| Fault::Unread)?.len();
    if length > VIDEO_MAX {
        return Err(Fault::TooLarge);
    }
    let number = numbered(path, step)?;
    let mut grid: Option<Grid> = None;
    let mut first: Option<image::RgbaImage> = None;
    let mut turn = 0;
    let mut stopped = false;
    let done = video_frames::each(path, |frame| {
        let far = frame.at.as_secs_f32() / frame.length.as_secs_f32().max(0.001);
        if !step(far.clamp(0.0, 1.0)) {
            stopped = true;
            return false;
        }
        if first.is_none() {
            turn = frame.turn;
            let (rgba, w, h) = frame.pixels(1);
            first = image::RgbaImage::from_raw(w, h, rgba);
        }
        let every = (frame.width.max(frame.height) / LOOKED_AT).max(1);
        let (rgba, w, h) = frame.pixels(every);
        let seen = core::grid(&rgba, w, h);
        match &mut grid {
            Some(all) => all.merge(&seen),
            None => grid = Some(seen),
        }
        true
    });
    if stopped {
        return Err(Fault::Stopped);
    }
    // A video cut short still loops as far as it goes.
    if let Err(e) = done {
        crate::log::error("theme", &format!("a video: {e}"));
    }
    let (Some(grid), Some(first)) = (grid, first) else {
        return Err(Fault::Unread);
    };
    let first = match turn {
        1 => image::imageops::rotate90(&first),
        2 => image::imageops::rotate180(&first),
        3 => image::imageops::rotate270(&first),
        _ => first,
    };
    let (width, height) = first.dimensions();
    let colours_of = first.as_raw().clone();
    let first = DynamicImage::ImageRgba8(first);
    let small = if width.max(height) > STILL_SIDE {
        first.resize(
            STILL_SIDE,
            STILL_SIDE,
            image::imageops::FilterType::Triangle,
        )
    } else {
        first
    };
    let still = jpeg(&small).ok_or(Fault::Unread)?;
    let small = as_shown(&still)?;
    let mut grid = grid.turned(turn);
    grid.merge(&core::grid(small.as_raw(), small.width(), small.height()));
    let media = Media {
        file: format!("video.{}", extension(path)),
        kind: Kind::Video,
        width,
        height,
    };
    Ok(Made {
        theme: theme(number.id(), path, media, "still.jpg", grid, &colours_of),
        still,
        video: Some(path.to_owned()),
        pixels: pixels(&small),
    })
}

/// The number of the file `path`, read piece by piece.
fn numbered(path: &Path, step: &mut dyn FnMut(f32) -> bool) -> Result<core::Number, Fault> {
    let mut file = std::fs::File::open(path).map_err(|_| Fault::Unread)?;
    let mut number = core::Number::default();
    let mut piece = vec![0; 1 << 20];
    loop {
        if !step(0.0) {
            return Err(Fault::Stopped);
        }
        match file.read(&mut piece) {
            Ok(0) => return Ok(number),
            Ok(n) => number.take(&piece[..n]),
            Err(_) => return Err(Fault::Unread),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of the test's own, gone with it.
    struct File(PathBuf);

    impl File {
        fn new(name: &str, bytes: &[u8]) -> Self {
            let dir = std::env::temp_dir().join(format!("vanta-media-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            Self(path)
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// `w` by `h`: its left half red, its right half a light grey.
    fn halves(w: u32, h: u32) -> image::RgbImage {
        image::RgbImage::from_fn(w, h, |x, _| {
            if x < w / 2 {
                image::Rgb([200, 20, 20])
            } else {
                image::Rgb([230, 230, 230])
            }
        })
    }

    fn encoded(picture: &image::RgbImage, format: image::ImageFormat) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn a_picture_makes_a_theme_with_its_own_colours() {
        let png = encoded(&halves(320, 180), image::ImageFormat::Png);
        let file = File::new("قهوة  my desk.png", &png);
        let made = read(&file.0, &mut |_| true).unwrap();
        let t = &made.theme;
        assert_eq!(t.check(), Ok(()));
        assert_eq!(t.name_in("ar"), "قهوة my desk");
        assert_eq!((t.media.width, t.media.height), (320, 180));
        assert_eq!((t.media.kind, t.media.file == t.still), (Kind::Image, true));
        assert!(t.colours.accent[0] > 170 && t.colours.accent[1] < 60);
        assert!(t.colours.tint[1] > 215);
        // Its right half needs a scrim and its left half none.
        assert!(t.grid.max[0] < 120 && t.grid.max[47] > 215);
        assert!(image::load_from_memory(&made.still).is_ok());
        assert_eq!((made.pixels.width, made.pixels.height), (320, 180));
        // The same file is the same theme; another is not.
        let again = read(&file.0, &mut |_| true).unwrap();
        assert_eq!(again.theme.id, t.id);
        let other = File::new(
            "b.png",
            &encoded(&halves(300, 180), image::ImageFormat::Png),
        );
        let other = read(&other.0, &mut |_| true).unwrap();
        assert_ne!(other.theme.id, t.id);
    }

    #[test]
    fn a_large_picture_is_made_smaller_and_a_clear_one_lies_on_black() {
        let wide = encoded(&halves(3000, 300), image::ImageFormat::Jpeg);
        let file = File::new("wide.jpg", &wide);
        let made = read(&file.0, &mut |_| true).unwrap();
        assert_eq!(
            (made.theme.media.width, made.theme.media.height),
            (2560, 256)
        );
        let clear = image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 255, 255, 0]));
        let mut png = std::io::Cursor::new(Vec::new());
        clear.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let file = File::new("clear.png", &png.into_inner());
        let made = read(&file.0, &mut |_| true).unwrap();
        assert!(made.theme.grid.max.iter().all(|&g| g < 4));
    }

    #[test]
    fn every_picture_format_vanta_writes_is_read() {
        for (name, format) in [
            ("a.bmp", image::ImageFormat::Bmp),
            ("a.gif", image::ImageFormat::Gif),
            ("a.webp", image::ImageFormat::WebP),
            ("a.jpg", image::ImageFormat::Jpeg),
        ] {
            let file = File::new(name, &encoded(&halves(96, 64), format));
            let made = read(&file.0, &mut |_| true);
            assert_eq!(
                made.map(|m| (m.theme.media.width, m.theme.media.height)),
                Ok((96, 64)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_file_that_is_neither_makes_none() {
        for name in ["not.png", "not.mp4", "not.txt"] {
            let file = File::new(name, b"nothing Windows can show");
            let made = read(&file.0, &mut |_| true);
            assert_eq!(made.err(), Some(Fault::Unread), "{name}");
        }
        let gone = std::env::temp_dir().join("vanta-no-such-file.png");
        assert_eq!(read(&gone, &mut |_| true).err(), Some(Fault::Unread));
    }

    /// The sample theme `id`.
    fn sample(id: &str) -> crate::home::theme::Found {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/themes");
        let file = dir.join(format!("{id}.vantatheme"));
        let theme = crate::home::theme::read_pack(&file)
            .unwrap()
            .themes
            .remove(0);
        crate::home::theme::Found { file, theme }
    }

    /// Its loop.
    fn own_video(id: &str) -> Vec<u8> {
        let found = sample(id);
        let f = std::fs::File::open(&found.file).unwrap();
        let mut zip = zip::ZipArchive::new(f).unwrap();
        let mut bytes = Vec::new();
        zip.by_name(&found.theme.media.file)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        bytes
    }

    #[test]
    fn a_video_makes_a_theme_that_minds_every_frame() {
        let file = File::new("loop.mp4", &own_video("ember"));
        let mut far = Vec::new();
        let made = read(&file.0, &mut |f| {
            far.push(f);
            true
        })
        .unwrap();
        let t = &made.theme;
        assert_eq!(t.check(), Ok(()));
        assert_eq!(t.media.kind, Kind::Video);
        assert_eq!((t.media.width, t.media.height), (640, 360));
        assert_eq!(
            (t.media.file.as_str(), t.still.as_str()),
            ("video.mp4", "still.jpg")
        );
        assert_eq!(made.video.as_deref(), Some(file.0.as_path()));
        // It said how far it was, from its start to its end.
        assert!(far.len() > 100 && far.windows(2).all(|w| w[0] <= w[1]));
        assert!(far.last().is_some_and(|&f| f > 0.95));
        // The grid is every frame's, not the first's alone.
        let still = as_shown(&made.still).unwrap();
        let first = core::grid(still.as_raw(), still.width(), still.height());
        let mut lighter = 0;
        for (a, b) in t.grid.max.iter().zip(&first.max) {
            assert!(a >= b);
            lighter += usize::from(*a > b.saturating_add(10));
        }
        assert!(lighter > 20, "{lighter} cells are lighter later on");
        // And much as the samples' maker has it, which took the drawn
        // frames: the encoder leaves their dots softer and their edges
        // lighter.
        let own = sample("ember");
        assert_eq!((t.grid.w, t.grid.h), (own.theme.grid.w, own.theme.grid.h));
        let mean =
            |values: &[u8]| values.iter().map(|&v| f32::from(v)).sum::<f32>() / values.len() as f32;
        let (seen, drawn) = (mean(&t.grid.max), mean(&own.theme.grid.max));
        // Its first frame is as light as the drawn one: the colours are
        // read in the range the video has them in.
        let as_drawn = crate::home::theme::still_pixels(&own, 640).unwrap();
        let (a, b) = (mean(still.as_raw()), mean(&as_drawn.bgra));
        assert!((a - b).abs() < 2.0, "{a} for {b}");
        assert!((seen - drawn).abs() < 24.0, "{seen} for {drawn}");
    }

    #[test]
    fn a_video_stops_when_asked() {
        let file = File::new("stop.mp4", &own_video("ember"));
        let mut n = 0;
        let made = read(&file.0, &mut |_| {
            n += 1;
            n < 20
        });
        assert_eq!(made.err(), Some(Fault::Stopped));
        assert_eq!(n, 20);
    }

    /// A phone's video: `mp4` marked as shown a quarter turn clockwise (its
    /// track's matrix).
    fn turned(mut mp4: Vec<u8>) -> Vec<u8> {
        let at = mp4.windows(4).position(|w| w == b"tkhd").expect("a track");
        // The version, then the times by it, and so on to the matrix.
        let matrix = at + 4 + if mp4[at + 4] == 0 { 40 } else { 52 };
        let one = 0x0001_0000_i32;
        let turned = [0, one, 0, -one, 0, 0, 360 * one, 0, 0x4000_0000];
        for (i, v) in turned.into_iter().enumerate() {
            mp4[matrix + i * 4..matrix + i * 4 + 4].copy_from_slice(&v.to_be_bytes());
        }
        mp4
    }

    #[test]
    fn a_phones_video_is_seen_upright() {
        let flat = File::new("flat.mp4", &own_video("dune"));
        let phone = File::new("phone.mp4", &turned(own_video("dune")));
        let flat = read(&flat.0, &mut |_| true).unwrap().theme;
        let phone = read(&phone.0, &mut |_| true).unwrap();
        let t = &phone.theme;
        assert_eq!((t.media.width, t.media.height), (360, 640));
        assert_eq!((phone.pixels.width, phone.pixels.height), (360, 640));
        // The same light in the same places, but for the still's edges.
        let upright = flat.grid.turned(1);
        assert_eq!((t.grid.w, t.grid.h), (upright.w, upright.h));
        for (a, b) in t.grid.max.iter().zip(&upright.max) {
            assert!(a.abs_diff(*b) < 24, "{a} for {b}");
        }
        assert_eq!(t.check(), Ok(()));
    }

    #[test]
    fn a_video_is_told_to_the_player_as_what_it_is() {
        assert_eq!(content_type("video.webm"), "video/webm");
        assert_eq!(content_type("video.MKV"), "video/x-matroska");
        assert_eq!(content_type("loop.mp4"), "video/mp4");
        assert_eq!(content_type("nothing"), "video/mp4");
    }
}
