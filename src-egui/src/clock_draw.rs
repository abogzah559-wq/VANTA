//! Turns a clock's drawing (`clock_face`) into pixels, with the fonts of
//! this PC: Bahnschrift, Segoe UI and, when it is installed, Thmanyah. No
//! font travels with VANTA.

#![allow(unsafe_code)] // Mapping the font files, below.

use crate::clock_face::{Face, Type};
use crate::lock_ext::LockSafe;
use image::RgbaImage;
use resvg::{tiny_skia, usvg};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

/// Where Windows keeps fonts: everyone's, then this user's.
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(w) = std::env::var_os("WINDIR") {
        dirs.push(PathBuf::from(w).join("Fonts"));
    }
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(l).join(r"Microsoft\Windows\Fonts"));
    }
    dirs
}

/// The fonts the clock may use, read once.
fn fonts() -> Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        const WANTED: [&str; 7] = [
            "bahnschrift.ttf",
            "seguivar.ttf",
            "segoeui.ttf",
            "segoeuib.ttf",
            "seguisb.ttf",
            "segoeuil.ttf",
            "segoeuisl.ttf",
        ];
        for dir in font_dirs() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if WANTED.contains(&name.as_str()) || name.starts_with("thmanyah") {
                    let _ = db.load_font_file(entry.path());
                }
            }
        }
        // Each font file is opened once and stays mapped: otherwise it is
        // opened again for every piece of text drawn.
        let ids: Vec<_> = db.faces().map(|f| f.id).collect();
        for id in ids {
            // SAFETY: the mapped files are Windows' own installed fonts,
            // which aren't rewritten while they are in use.
            let _ = unsafe { db.make_shared_face_data(id) };
        }
        Arc::new(db)
    })
    .clone()
}

/// Whether Thmanyah is installed on this PC.
pub fn has_thmanyah() -> bool {
    fonts().faces().any(|f| {
        f.families
            .iter()
            .any(|(name, _)| name.to_lowercase().starts_with("thmanyah"))
    })
}

fn options() -> usvg::Options<'static> {
    usvg::Options {
        fontdb: fonts(),
        ..usvg::Options::default()
    }
}

/// How wide `text` comes out in `families` at `t`, in points (kept, since
/// the same few pieces are asked for every minute).
pub fn measure(families: &str, text: &str, t: Type) -> f32 {
    static KEPT: Mutex<Option<HashMap<String, f32>>> = Mutex::new(None);
    let key = format!("{families}|{}|{}|{text}", t.size, t.weight);
    if let Some(w) = KEPT.lock_safe().as_ref().and_then(|m| m.get(&key)) {
        return *w;
    }
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"2000\" height=\"200\"><text x=\"0\" y=\"100\" font-family=\"{families}\" font-size=\"{}\" font-weight=\"{}\">{}</text></svg>",
        t.size,
        t.weight,
        text.replace('&', "&amp;").replace('<', "&lt;")
    );
    let width = usvg::Tree::from_str(&svg, &options())
        .ok()
        .and_then(|tree| {
            tree.root().children().iter().find_map(|n| match n {
                usvg::Node::Text(text) => Some(text.bounding_box().width()),
                _ => None,
            })
        })
        // No font at all: a guess keeps the layout sane.
        .unwrap_or(text.chars().count() as f32 * t.size * 0.55);
    let mut kept = KEPT.lock_safe();
    let map = kept.get_or_insert_with(HashMap::new);
    if map.len() > 2000 {
        map.clear();
    }
    map.insert(key, width);
    width
}

fn pixmap(face: &Face, scale: f32) -> Option<tiny_skia::Pixmap> {
    svg_pixmap(&face.svg(), face.width, face.height, scale)
}

fn svg_pixmap(svg: &str, width: f32, height: f32, scale: f32) -> Option<tiny_skia::Pixmap> {
    let tree = usvg::Tree::from_str(svg, &options()).ok()?;
    let (w, h) = (
        (width * scale).ceil() as u32,
        (height * scale).ceil() as u32,
    );
    let mut pixmap = tiny_skia::Pixmap::new(w.max(1), h.max(1))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(pixmap)
}

/// The face as a picture, `scale` pixels to the point.
pub fn picture(face: &Face, scale: f32) -> Option<RgbaImage> {
    let pixmap = pixmap(face, scale)?;
    let mut out = RgbaImage::new(pixmap.width(), pixmap.height());
    for (px, p) in out.pixels_mut().zip(pixmap.pixels()) {
        let c = p.demultiply();
        *px = image::Rgba([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Some(out)
}

/// The face as Windows wants it for a see-through window: blue, green,
/// red, alpha, each colour already multiplied by the alpha. Width, height,
/// bytes.
pub fn layer(face: &Face, scale: f32) -> Option<(u32, u32, Vec<u8>)> {
    as_layer(&pixmap(face, scale)?)
}

/// Any drawing of `width` × `height` points, with this PC's fonts, as
/// [`layer`] gives a clock's.
pub fn svg_layer(svg: &str, width: f32, height: f32, scale: f32) -> Option<(u32, u32, Vec<u8>)> {
    as_layer(&svg_pixmap(svg, width, height, scale)?)
}

#[allow(clippy::unnecessary_wraps)] // Reads as the last step of either caller.
fn as_layer(pixmap: &tiny_skia::Pixmap) -> Option<(u32, u32, Vec<u8>)> {
    let mut out = Vec::with_capacity(pixmap.data().len());
    for p in pixmap.pixels() {
        out.extend_from_slice(&[p.blue(), p.green(), p.red(), p.alpha()]);
    }
    Some((pixmap.width(), pixmap.height(), out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock_face::{self, Clock, Flip, Font, Now, Setting, Style};

    fn now() -> Now {
        Now {
            hour: 22,
            minute: 48,
            second: 30,
            weekday: 5,
            day: 5,
            month: 12,
            year: 2026,
            hijri: None,
        }
    }

    /// Every style drawn with this PC's fonts. With `VANTA_DUMP` set to a
    /// folder the pictures are written there, to look at.
    #[test]
    #[cfg(windows)]
    fn every_style_comes_out_as_a_picture_with_ink_in_it() {
        let dump = std::env::var_os("VANTA_DUMP").map(PathBuf::from);
        for style in Style::ALL {
            for (arabic, at_left) in [(false, false), (true, true)] {
                let c = Clock {
                    style,
                    font: Font::Geometric,
                    ..Clock::default()
                };
                let families = c.font.families();
                let measure = |text: &str, t: Type| measure(families, text, t);
                let s = Setting {
                    arabic,
                    at_left,
                    light_taskbar: false,
                    families,
                    measure: &measure,
                };
                let flip = (style == Style::Flip).then(|| Flip {
                    from: vec!["10".into(), "47".into()],
                    progress: 0.3,
                });
                let face = clock_face::face(&c, &now(), &s, flip.as_ref());
                let img = picture(&face, 2.0).expect("a picture");
                assert_eq!(img.height(), 96);
                let ink = img.pixels().filter(|p| p[3] > 128).count();
                assert!(ink > 300, "{style:?}: {ink} solid pixels");
                if let Some(dir) = &dump {
                    let mut on_dark = RgbaImage::from_pixel(
                        img.width(),
                        img.height(),
                        image::Rgba([28, 28, 32, 255]),
                    );
                    image::imageops::overlay(&mut on_dark, &img, 0, 0);
                    let _ = on_dark.save(dir.join(format!(
                        "clock-{style:?}-{}.png",
                        if arabic { "ar" } else { "en" }
                    )));
                }
            }
        }
    }

    /// How long one picture takes (run with `--release --ignored
    /// --nocapture` to see): what a turning card costs thirty times a
    /// second.
    #[test]
    #[ignore = "a measurement, not a check"]
    #[cfg(windows)]
    fn how_long_a_picture_takes() {
        for style in Style::ALL {
            let c = Clock {
                style,
                seconds: true,
                ..Clock::default()
            };
            let families = c.font.families();
            let measure = |text: &str, t: Type| measure(families, text, t);
            let s = Setting {
                arabic: true,
                at_left: true,
                light_taskbar: false,
                families,
                measure: &measure,
            };
            let flip = (style == Style::Flip).then(|| Flip {
                from: vec!["10".into(), "47".into(), "29".into()],
                progress: 0.4,
            });
            let started = std::time::Instant::now();
            for _ in 0..50 {
                let _ = clock_face::face(&c, &now(), &s, flip.as_ref());
            }
            let laying = started.elapsed() / 50;
            let face = clock_face::face(&c, &now(), &s, flip.as_ref());
            let started = std::time::Instant::now();
            for _ in 0..50 {
                let _ = usvg::Tree::from_str(&face.svg(), &options());
            }
            let reading = started.elapsed() / 50;
            let started = std::time::Instant::now();
            for _ in 0..50 {
                let _ = layer(&face, 1.5);
            }
            let whole = started.elapsed() / 50;
            // After a pause the processor has gone slow and cold: this is
            // what a frame of a turning card really costs.
            let mut spaced = std::time::Duration::ZERO;
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(50));
                let t = std::time::Instant::now();
                let _ = layer(&face, 1.5);
                spaced += t.elapsed();
            }
            println!(
                "{style:?}: layout {laying:?}, reading the drawing {reading:?}, whole picture {whole:?}, after a pause {:?}",
                spaced / 20
            );
        }
    }
    #[test]
    #[cfg(windows)]
    fn text_is_measured_with_the_real_font() {
        let t = Type {
            size: 22.0,
            weight: 700,
        };
        let one = measure("Segoe UI", "0", t);
        let five = measure("Segoe UI", "00:00", t);
        assert!(one > 8.0 && one < 20.0, "{one}");
        assert!(five > one * 3.5 && five < one * 5.5, "{five}");
    }
}
