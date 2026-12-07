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
use tzt_core::desktop_background::{self, DesktopBackground, ScreenPicture, ScreenView, View};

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
        let _ = tzt_core::settings::write_whole(folder(dir).join("dim.json"), s);
    }
}

/// The original picture behind `path` (itself when it is no copy).
fn original(map: &BTreeMap<String, String>, path: &str) -> String {
    map.get(path).cloned().unwrap_or_else(|| path.to_owned())
}

/// Pictures decoded lately, by path: decoding a large photo takes longer
/// than a hand on a slider waits, so each is decoded once.
type Decoded = std::sync::Arc<(
    image::DynamicImage,
    std::sync::Arc<crate::wallpaper_preview::Source>,
)>;

fn decoded(path: &str) -> Result<Decoded, String> {
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<Vec<(String, std::time::SystemTime, Decoded)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let stamp = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(std::time::UNIX_EPOCH);
    {
        let c = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, _, d)) = c.iter().find(|(p, t, _)| p == path && *t == stamp) {
            return Ok(Arc::clone(d));
        }
    }
    let img = image::open(path).map_err(|e| format!("{path}: {e}"))?;
    let src = Arc::new(crate::wallpaper_preview::Source::from_image(&img));
    let d: Decoded = Arc::new((img, src));
    let mut c = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    c.retain(|(p, _, _)| p != path);
    c.push((path.to_owned(), stamp, Arc::clone(&d)));
    // A few screens' pictures; older ones go.
    while c.len() > 4 {
        c.remove(0);
    }
    Ok(d)
}

/// A copy of `src` darkened by `dim` (0–1) and, with a `view`, cut to it
/// for a `screen`-sized screen; made if it isn't there yet.
fn dimmed_copy(
    dir: &Path,
    src: &str,
    dim: f32,
    view: Option<(View, (u32, u32))>,
    fast: bool,
) -> Result<String, String> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    fast.hash(&mut h);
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
        let dec = decoded(src)?;
        let img = &dec.0;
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
                // While a slider moves: quick; once it settles: the best.
                let filter = if fast {
                    image::imageops::FilterType::Triangle
                } else {
                    image::imageops::FilterType::Lanczos3
                };
                cut.resize_exact(sw.max(1), sh.max(1), filter)
            }
            None => img.clone(),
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
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(
            std::io::BufWriter::new(file),
            if fast { 85 } else { 97 },
        );
        enc.encode_image(&rgb).map_err(|e| e.to_string())?;
    }
    Ok(out.display().to_string())
}

/// A custom framing: every screen's, and those screens with their own.
pub type Framing = (View, Vec<ScreenView>);

/// Shows every screen's picture darkened by `dim` (0 = as it is) and, with
/// a `framing`, cut as each screen's framing says. `fast` while a slider
/// still moves (a quicker, slightly softer copy).
pub fn apply(
    dir: &Path,
    chosen: Option<&DesktopBackground>,
    dim: f32,
    framing: Option<&Framing>,
    fast: bool,
) -> Result<(), String> {
    // The profile's own pictures; without one, what Windows shows.
    let Some(mut bg): Option<DesktopBackground> =
        chosen.cloned().or_else(desktop_background::current)
    else {
        return Err("no desktop background to read".into());
    };
    if bg.paths().any(desktop_background::is_video) {
        // A video background is darkened by its own player.
        return Ok(());
    }
    let screens = desktop_background::screens();
    let size = |s: &desktop_background::Screen| {
        let (w, h) = s.size();
        (w.max(1) as u32, h.max(1) as u32)
    };
    let view_for = |id: &str| {
        framing.map(|(all, each)| {
            each.iter()
                .find(|v| v.screen == id)
                .map_or(*all, |v| v.view)
        })
    };
    let mut map = load_map(dir);
    let plain = dim <= 0.005 && framing.is_none();
    let mut copy_of = |path: &str, screen: Option<&desktop_background::Screen>| {
        if path.is_empty() {
            return Ok::<String, String>(String::new());
        }
        let orig = original(&map, path);
        if plain {
            return Ok(orig);
        }
        let view = screen.and_then(|s| view_for(&s.id).map(|v| (v, size(s))));
        let copy = dimmed_copy(dir, &orig, dim, view, fast)?;
        map.insert(copy.clone(), orig);
        Ok(copy)
    };
    if framing.is_some() && !screens.is_empty() {
        // Each screen is cut to its own size and framing, so each gets its
        // own copy — even when they all show the same picture.
        let mut each = Vec::with_capacity(screens.len());
        for s in &screens {
            let path = bg.path_for(&s.id).to_owned();
            each.push(ScreenPicture {
                screen: s.id.clone(),
                path: copy_of(&path, Some(s))?,
            });
        }
        let main = screens.iter().find(|s| s.is_main()).or(screens.first());
        if let Some(main) = main {
            bg.path = each
                .iter()
                .find(|p| p.screen == main.id)
                .map_or_else(String::new, |p| p.path.clone());
        }
        bg.screens = each;
        bg.fit = desktop_background::Fit::Fill;
    } else {
        bg.path = copy_of(&bg.path.clone(), None)?;
        let mut screens_now = std::mem::take(&mut bg.screens);
        for s in &mut screens_now {
            s.path = copy_of(&s.path.clone(), None)?;
        }
        bg.screens = screens_now;
    }
    save_map(dir, &map);
    desktop_background::show(&bg)
}

/// What the live preview shows on each screen for this background,
/// darkening and framing; empty when the preview can't match what Windows
/// will show (a fit other than Fill, Stretch or a custom framing).
pub fn preview_frames(
    dir: &Path,
    chosen: Option<&DesktopBackground>,
    dim: f32,
    framing: Option<&Framing>,
) -> Vec<crate::wallpaper_preview::Frame> {
    use desktop_background::Fit;
    let Some(bg) = chosen.cloned().or_else(desktop_background::current) else {
        return Vec::new();
    };
    if framing.is_none() && !matches!(bg.fit, Fit::Fill | Fit::Stretch) {
        return Vec::new();
    }
    let map = load_map(dir);
    let mut out = Vec::new();
    for s in desktop_background::screens() {
        let path = original(&map, bg.path_for(&s.id));
        if path.is_empty() || desktop_background::is_video(&path) {
            continue;
        }
        let Ok(dec) = decoded(&path) else {
            continue;
        };
        let (w, h) = (dec.0.width() as f32, dec.0.height() as f32);
        let (sw, sh) = s.size();
        let size = (sw.max(1) as f32, sh.max(1) as f32);
        let crop = match framing {
            Some((all, each)) => each
                .iter()
                .find(|v| v.screen == s.id)
                .map_or(*all, |v| v.view)
                .crop((w, h), size),
            None if bg.fit == Fit::Stretch => [0.0, 0.0, 1.0, 1.0],
            None => View::default().crop((w, h), size),
        };
        out.push(crate::wallpaper_preview::Frame {
            screen: s.rect,
            source: std::sync::Arc::clone(&dec.1),
            crop,
            dim,
        });
    }
    out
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
        let out = dimmed_copy(&dir, &src.display().to_string(), 0.5, None, false).unwrap();
        let px = image::open(&out).unwrap().to_rgb8().get_pixel(1, 1).0;
        assert!((95..=105).contains(&px[0]), "{px:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
