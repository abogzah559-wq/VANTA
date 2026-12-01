//! Darkening and framing a picture background: a copy of each screen's
//! picture is made — darkened like the video background's Darken, and cut
//! to a custom framing (zoomed and moved) when the fit is Custom — once per
//! picture and setting, and shown in its place. With neither, the
//! originals come back.
//!
//! Which copy belongs to which original is remembered in `dim.json` next
//! to the copies, so a copy is never darkened twice.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tzt_core::desktop_background::{self, DesktopBackground, View};

fn folder(dir: &Path) -> PathBuf {
    dir.join("dimmed-backgrounds")
}

fn load_map(dir: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(folder(dir).join("dim.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_map(dir: &Path, map: &BTreeMap<String, String>) {
    let _ = std::fs::create_dir_all(folder(dir));
    if let Ok(s) = serde_json::to_string_pretty(map) {
        let _ = std::fs::write(folder(dir).join("dim.json"), s);
    }
}

/// The original picture behind `path` (itself when it is no copy).
fn original(map: &BTreeMap<String, String>, path: &str) -> String {
    map.get(path).cloned().unwrap_or_else(|| path.to_owned())
}

/// A copy of `src` darkened by `dim` (0–1) and, with a `view`, cut to it
/// for a `screen`-sized screen; made if it isn't there yet.
fn dimmed_copy(
    dir: &Path,
    src: &str,
    dim: f32,
    view: Option<(View, (u32, u32))>,
) -> Result<String, String> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    if let Some((v, size)) = view {
        (
            (v.zoom * 1000.0) as i32,
            (v.x * 1000.0) as i32,
            (v.y * 1000.0) as i32,
            size,
        )
            .hash(&mut h);
    }
    let pct = (dim * 100.0).round() as u32;
    let out = folder(dir).join(format!("{:016x}-{pct}.jpg", h.finish()));
    if !out.is_file() {
        let img = image::open(src).map_err(|e| format!("{src}: {e}"))?;
        let img = match view {
            Some((v, (sw, sh))) => {
                let (w, h) = (img.width() as f32, img.height() as f32);
                let c = v.crop((w, h), (sw as f32, sh as f32));
                let x = (c[0] * w).round().max(0.0) as u32;
                let y = (c[1] * h).round().max(0.0) as u32;
                let cw = ((c[2] - c[0]) * w).round().max(1.0) as u32;
                let ch = ((c[3] - c[1]) * h).round().max(1.0) as u32;
                let cut = img.crop_imm(x, y, cw.min(img.width() - x), ch.min(img.height() - y));
                // Cut at the screen's own size, so Windows doesn't scale again.
                cut.resize_exact(sw.max(1), sh.max(1), image::imageops::FilterType::Lanczos3)
            }
            None => img,
        };
        let mut rgb = img.to_rgb8();
        let keep = 1.0 - dim.clamp(0.0, 0.9);
        if keep < 0.999 {
            for px in rgb.pixels_mut() {
                for c in px.0.iter_mut() {
                    *c = (f32::from(*c) * keep).round() as u8;
                }
            }
        }
        std::fs::create_dir_all(folder(dir)).map_err(|e| e.to_string())?;
        let file = std::fs::File::create(&out).map_err(|e| e.to_string())?;
        let mut enc =
            image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(file), 97);
        enc.encode_image(&rgb).map_err(|e| e.to_string())?;
    }
    Ok(out.display().to_string())
}

/// Shows every screen's picture darkened by `dim` (0 = as it is) and, with
/// a `view`, framed by it.
pub fn apply(dir: &Path, dim: f32, view: Option<View>) -> Result<(), String> {
    let Some(mut bg): Option<DesktopBackground> = desktop_background::current() else {
        return Err("no desktop background to read".into());
    };
    let screens = desktop_background::screens();
    let size_of = |id: Option<&str>| {
        let s = match id {
            Some(id) => screens.iter().find(|s| s.id == id),
            None => screens.iter().find(|s| s.is_main()).or(screens.first()),
        };
        s.map_or((1920, 1080), |s| {
            let (w, h) = s.size();
            (w.max(1) as u32, h.max(1) as u32)
        })
    };
    let mut map = load_map(dir);
    let mut change = |path: &mut String, screen: Option<&str>| -> Result<(), String> {
        if path.is_empty() {
            return Ok(());
        }
        let orig = original(&map, path);
        let next = if dim <= 0.005 && view.is_none() {
            orig
        } else {
            let copy = dimmed_copy(dir, &orig, dim, view.map(|v| (v, size_of(screen))))?;
            map.insert(copy.clone(), orig);
            copy
        };
        *path = next;
        Ok(())
    };
    change(&mut bg.path, None)?;
    for s in &mut bg.screens {
        let id = s.screen.clone();
        change(&mut s.path, Some(&id))?;
    }
    save_map(dir, &map);
    if view.is_some() {
        bg.fit = desktop_background::Fit::Fill;
    }
    desktop_background::show(&bg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_leads_back_to_its_original() {
        let mut map = BTreeMap::new();
        map.insert("copy.jpg".to_owned(), "photo.jpg".to_owned());
        assert_eq!(original(&map, "copy.jpg"), "photo.jpg");
        assert_eq!(original(&map, "other.jpg"), "other.jpg");
    }

    #[test]
    fn a_dimmed_copy_is_darker() {
        let dir = std::env::temp_dir().join(format!("dim-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("white.png");
        image::RgbImage::from_pixel(4, 4, image::Rgb([200, 200, 200]))
            .save(&src)
            .unwrap();
        let out = dimmed_copy(&dir, &src.display().to_string(), 0.5, None).unwrap();
        let px = image::open(&out).unwrap().to_rgb8().get_pixel(1, 1).0;
        assert!((95..=105).contains(&px[0]), "{px:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
