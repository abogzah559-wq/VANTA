//! The pictures Windows shows for the Desktop page (`07` P3.1): a copy of
//! each, darkened, blurred and tinted as asked and, with a custom framing,
//! cut to each screen (0.1.0's `picture_dim`, which this replaces). The
//! originals are never touched; the copies live in `<data>\wallpapers\`,
//! named by what made them, so each is made once. A picture that needs
//! none of it is given to Windows as it is.

use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use image::ImageDecoder;

use vanta_core::desktop::Adjust;
use vanta_core::desktop_background::{DesktopBackground, Fit, Screen, View};

/// Where the copies are.
pub fn folder(data: &Path) -> PathBuf {
    data.join("wallpapers")
}

/// The width the blur is given for.
const BLUR_WIDTH: f32 = 1920.0;

/// What Windows shows on `screen` for `bg` (whose picture there is
/// `picture`): the picture itself, or the copy made for it.
pub fn file_for(
    data: &Path,
    bg: &DesktopBackground,
    picture: &str,
    screen: &Screen,
    adjust: Adjust,
) -> Result<String, String> {
    let framed = bg.fit == Fit::Custom;
    if picture.is_empty() || (adjust.none() && !framed) {
        return Ok(picture.to_owned());
    }
    let (w, h) = screen.size();
    let cut = framed.then(|| (bg.view_for(&screen.id), (w.max(1) as u32, h.max(1) as u32)));
    copy(data, picture, cut, adjust).map(|p| p.display().to_string())
}

/// The copy's name: what made it (the picture as it is now, the cut,
/// the adjustments).
fn name(src: &Path, cut: Option<(View, (u32, u32))>, adjust: Adjust) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    if let Ok(m) = std::fs::metadata(src) {
        m.len().hash(&mut h);
        m.modified().ok().hash(&mut h);
    }
    if let Some((v, size)) = cut {
        [v.zoom, v.x, v.y]
            .map(|f| (f * 1000.0).round() as i32)
            .hash(&mut h);
        size.hash(&mut h);
    }
    (adjust.blur * 10.0).round().to_bits().hash(&mut h);
    if let Some((c, a)) = adjust.tint {
        c.hash(&mut h);
        ((a * 100.0).round() as u32).hash(&mut h);
    }
    let dim = (adjust.dim * 100.0).round() as u32;
    format!("{:016x}-{dim}.jpg", h.finish())
}

/// The copy of `src` cut to `cut` (a framing for a screen's size) and
/// adjusted, made if it is not there yet.
fn copy(
    data: &Path,
    src: &str,
    cut: Option<(View, (u32, u32))>,
    adjust: Adjust,
) -> Result<PathBuf, String> {
    let src_path = Path::new(src);
    let out = folder(data).join(name(src_path, cut, adjust));
    if out.is_file() {
        return Ok(out);
    }
    let img = opened(src_path).map_err(|e| format!("{src}: {e}"))?;
    let img = match cut {
        Some((v, (sw, sh))) => {
            let (w, h) = (img.width() as f32, img.height() as f32);
            let c = v.crop((w, h), (sw as f32, sh as f32));
            let x = (c[0] * w).round().max(0.0) as u32;
            let y = (c[1] * h).round().max(0.0) as u32;
            let cw = ((c[2] - c[0]) * w).round().max(1.0) as u32;
            let ch = ((c[3] - c[1]) * h).round().max(1.0) as u32;
            let part = img.crop_imm(
                x.min(img.width() - 1),
                y.min(img.height() - 1),
                cw.min(img.width() - x.min(img.width() - 1)),
                ch.min(img.height() - y.min(img.height() - 1)),
            );
            // At the screen's own size, so Windows does not scale it again.
            part.resize_exact(sw.max(1), sh.max(1), image::imageops::FilterType::Lanczos3)
        }
        None => img,
    };
    let rgb = adjusted(img.to_rgb8(), adjust);
    std::fs::create_dir_all(folder(data)).map_err(|e| e.to_string())?;
    // Whole under its name or not at all: a name that is there is a copy
    // that is used from then on.
    let part = out.with_extension(format!("{}.part", PARTS.fetch_add(1, Ordering::Relaxed)));
    let written = whole(&part, &rgb).and_then(|()| std::fs::rename(&part, &out));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        return Err(e.to_string());
    }
    Ok(out)
}

/// Copies being written now have names of their own.
static PARTS: AtomicU32 = AtomicU32::new(0);

fn whole(at: &Path, rgb: &image::RgbImage) -> std::io::Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(at)?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 97)
        .encode_image(rgb)
        .map_err(std::io::Error::other)?;
    file.flush()?;
    file.get_ref().sync_all()
}

/// The picture at `path` the way it is looked at: read by what it is, not
/// by its name (many a ".jpg" is a PNG), and turned as its camera says.
pub fn opened(path: &Path) -> image::ImageResult<image::DynamicImage> {
    let mut picture = image::ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let turn = picture.orientation()?;
    let mut img = image::DynamicImage::from_decoder(picture)?;
    img.apply_orientation(turn);
    Ok(img)
}

/// `rgb` blurred, tinted and darkened.
pub fn adjusted(rgb: image::RgbImage, adjust: Adjust) -> image::RgbImage {
    let mut rgb = if adjust.blur > 0.0 {
        let sigma = adjust.blur * rgb.width() as f32 / BLUR_WIDTH;
        image::imageops::fast_blur(&rgb, sigma.max(0.1))
    } else {
        rgb
    };
    let keep = 1.0 - adjust.dim;
    let tint = adjust.tint.map(|(c, a)| (c.map(f32::from), a));
    if keep >= 0.999 && tint.is_none() {
        return rgb;
    }
    for px in rgb.pixels_mut() {
        for (i, ch) in px.0.iter_mut().enumerate() {
            let mut v = f32::from(*ch);
            if let Some((c, a)) = tint {
                v += (c[i] - v) * a;
            }
            *ch = (v * keep).round().clamp(0.0, 255.0) as u8;
        }
    }
    rgb
}

/// Removes the copies no file in `keep` is (Windows no longer shows them,
/// nor will a choice the settings hold).
pub fn sweep(data: &Path, keep: &[String]) {
    let Ok(list) = std::fs::read_dir(folder(data)) else {
        return;
    };
    for e in list.flatten() {
        let path = e.path();
        let kept = keep
            .iter()
            .any(|k| Path::new(k).eq(&path) || k.eq_ignore_ascii_case(&path.display().to_string()));
        if !kept
            && path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("jpg") || x.eq_ignore_ascii_case("part"))
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for a test, removed after it.
    struct Tmp(PathBuf);

    impl Tmp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("vanta-desktop-copy-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn screen() -> Screen {
        Screen {
            id: "one".into(),
            rect: [0, 0, 8, 4],
        }
    }

    fn bg(path: &str, fit: Fit) -> DesktopBackground {
        DesktopBackground {
            path: path.into(),
            fit,
            screens: Vec::new(),
            view: None,
            views: Vec::new(),
        }
    }

    #[test]
    fn a_picture_needing_nothing_is_shown_as_it_is() {
        let data = Tmp::new("plain");
        let file = file_for(
            data.path(),
            &bg("a.jpg", Fit::Fill),
            "a.jpg",
            &screen(),
            Adjust::default(),
        );
        assert_eq!(file.unwrap(), "a.jpg");
        assert!(!folder(data.path()).exists());
    }

    #[test]
    fn an_adjusted_copy_is_darker_tinted_and_made_once() {
        let data = Tmp::new("grey");
        let src = data.path().join("grey.png");
        image::RgbImage::from_pixel(8, 4, image::Rgb([200, 200, 200]))
            .save(&src)
            .unwrap();
        let src = src.display().to_string();
        let adjust = Adjust {
            dim: 0.5,
            blur: 0.0,
            tint: Some(([0, 0, 200], 0.5)),
        };
        let out = file_for(data.path(), &bg(&src, Fit::Fill), &src, &screen(), adjust).unwrap();
        assert_ne!(out, src);
        let px = image::open(&out).unwrap().to_rgb8().get_pixel(3, 2).0;
        // Tinted halfway to blue (100, 100, 200), then halved.
        for (got, want) in px.iter().zip([50u8, 50, 100]) {
            assert!(got.abs_diff(want) <= 3, "{px:?}");
        }
        let again = file_for(data.path(), &bg(&src, Fit::Fill), &src, &screen(), adjust).unwrap();
        assert_eq!(again, out);
        assert_eq!(std::fs::read_dir(folder(data.path())).unwrap().count(), 1);
        // Swept once nothing keeps it.
        sweep(data.path(), &[]);
        assert!(!Path::new(&out).exists());
    }

    /// Pictures saved from a page are often of another kind than their name
    /// says.
    #[test]
    fn a_picture_is_read_by_what_it_holds() {
        let data = Tmp::new("kind");
        let png = data.path().join("a.png");
        image::RgbImage::from_pixel(6, 4, image::Rgb([9, 90, 200]))
            .save(&png)
            .unwrap();
        let named = data.path().join("a.jpg");
        std::fs::rename(&png, &named).unwrap();
        assert!(image::open(&named).is_err());
        let read = opened(&named).unwrap().to_rgb8();
        assert_eq!(
            (read.dimensions(), read.get_pixel(3, 2).0),
            ((6, 4), [9, 90, 200])
        );
    }

    #[test]
    fn a_custom_framing_is_cut_at_the_screens_size() {
        let data = Tmp::new("wide");
        let src = data.path().join("wide.png");
        image::RgbImage::from_fn(40, 10, |x, _| image::Rgb([(x * 6) as u8, 0, 0]))
            .save(&src)
            .unwrap();
        let src = src.display().to_string();
        let mut b = bg(&src, Fit::Custom);
        b.view = Some(View {
            zoom: 1.0,
            x: 1.0,
            y: 0.0,
        });
        let out = file_for(data.path(), &b, &src, &screen(), Adjust::default()).unwrap();
        let img = image::open(&out).unwrap().to_rgb8();
        assert_eq!(img.dimensions(), (8, 4));
        // The right end of the picture: its reddest part.
        assert!(img.get_pixel(7, 2).0[0] > 200, "{:?}", img.get_pixel(7, 2));
    }

    #[test]
    fn blur_softens_an_edge() {
        let sharp = image::RgbImage::from_fn(64, 8, |x, _| {
            image::Rgb(if x < 32 { [0, 0, 0] } else { [255, 255, 255] })
        });
        let soft = adjusted(
            sharp,
            Adjust {
                blur: 120.0,
                ..Adjust::default()
            },
        );
        let edge = soft.get_pixel(31, 4).0[0];
        assert!((40..=215).contains(&edge), "{edge}");
    }
}
