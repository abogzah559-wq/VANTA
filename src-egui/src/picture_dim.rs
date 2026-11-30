//! Darkening a picture background, like the video background's Darken:
//! a darkened copy of each screen's picture is made (once per picture and
//! level) and shown in its place; at 0 % the originals come back.
//!
//! Which copy belongs to which original is remembered in `dim.json` next
//! to the copies, so a copy is never darkened twice.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tzt_core::desktop_background::{self, DesktopBackground};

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

/// A darkened copy of `src` at `dim` (0–1), made if it isn't there yet.
fn dimmed_copy(dir: &Path, src: &str, dim: f32) -> Result<String, String> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    let pct = (dim * 100.0).round() as u32;
    let out = folder(dir).join(format!("{:016x}-{pct}.jpg", h.finish()));
    if !out.is_file() {
        let img = image::open(src).map_err(|e| format!("{src}: {e}"))?;
        let mut rgb = img.to_rgb8();
        let keep = 1.0 - dim.clamp(0.0, 0.9);
        for px in rgb.pixels_mut() {
            for c in px.0.iter_mut() {
                *c = (f32::from(*c) * keep).round() as u8;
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

/// Shows every screen's picture darkened by `dim` (0 = the originals).
pub fn apply(dir: &Path, dim: f32) -> Result<(), String> {
    let Some(mut bg): Option<DesktopBackground> = desktop_background::current() else {
        return Err("no desktop background to read".into());
    };
    let mut map = load_map(dir);
    let mut change = |path: &mut String| -> Result<(), String> {
        if path.is_empty() {
            return Ok(());
        }
        let orig = original(&map, path);
        let next = if dim <= 0.005 {
            orig
        } else {
            let copy = dimmed_copy(dir, &orig, dim)?;
            map.insert(copy.clone(), orig);
            copy
        };
        *path = next;
        Ok(())
    };
    change(&mut bg.path)?;
    for s in &mut bg.screens {
        change(&mut s.path)?;
    }
    save_map(dir, &map);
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
        let out = dimmed_copy(&dir, &src.display().to_string(), 0.5).unwrap();
        let px = image::open(&out).unwrap().to_rgb8().get_pixel(1, 1).0;
        assert!((95..=105).contains(&px[0]), "{px:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
