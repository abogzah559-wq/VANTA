//! The latest clips and screenshots, with small pictures, for the capture
//! panel's gallery. Read on a thread when the panel opens; the pictures
//! come from Windows' own thumbnail cache (the same Explorer shows), so a
//! clip's picture costs nothing to make.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// One saved capture.
#[derive(Clone)]
pub struct Item {
    pub path: PathBuf,
    pub modified: SystemTime,
    pub video: bool,
    /// The picture as RGBA, width and height.
    pub picture: Option<(Vec<u8>, u32, u32)>,
    /// A clip's length in seconds.
    pub duration: Option<f64>,
}

/// The gallery as last read; `None` while reading.
pub type Shared = Arc<Mutex<Option<Vec<Item>>>>;

const MEDIA: [&str; 5] = ["mp4", "png", "jpg", "jpeg", "mkv"];

/// The newest captures in `folder` and its game folders (one level down).
pub fn latest(folder: &Path, count: usize) -> Vec<Item> {
    let mut found = Vec::new();
    let mut visit = |dir: &Path| {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            let ext = path
                .extension()
                .map(|x| x.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if !MEDIA.contains(&ext.as_str()) {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            // A recording still being written is skipped.
            if meta.len() == 0 {
                continue;
            }
            found.push(Item {
                modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                video: ext == "mp4" || ext == "mkv",
                path,
                picture: None,
                duration: None,
            });
        }
    };
    visit(folder);
    if let Ok(entries) = std::fs::read_dir(folder) {
        for e in entries.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                visit(&e.path());
            }
        }
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.modified));
    found.truncate(count);
    found
}

/// Reads the gallery and its pictures on a thread.
pub fn refresh(folder: PathBuf, count: usize, into: &Shared, ctx: eframe::egui::Context) {
    *into.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let into = Arc::clone(into);
    let _ = std::thread::Builder::new()
        .name("gallery".into())
        .spawn(move || {
            let mut items = latest(&folder, count);
            for item in &mut items {
                item.picture = thumbnail(&item.path, 320);
                if item.video {
                    item.duration = crate::media_player::mp4_duration(&item.path);
                }
            }
            *into.lock().unwrap_or_else(|e| e.into_inner()) = Some(items);
            ctx.request_repaint();
        });
}

/// Windows' thumbnail for a file, as RGBA.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn thumbnail(path: &Path, size: i32) -> Option<(Vec<u8>, u32, u32)> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK,
    };
    // SAFETY: COM on this thread; the bitmap is read into a sized buffer
    // and deleted; the DC is deleted.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let item: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let bmp = item
            .GetImage(SIZE { cx: size, cy: size }, SIIGBF_BIGGERSIZEOK)
            .ok()?;
        let mut info = BITMAP::default();
        GetObjectW(
            bmp.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut info as *mut _ as *mut _),
        );
        let (w, h) = (info.bmWidth.max(0) as u32, info.bmHeight.unsigned_abs());
        if w == 0 || h == 0 {
            let _ = DeleteObject(bmp.into());
            return None;
        }
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            dc,
            bmp,
            0,
            h,
            Some(buf.as_mut_ptr().cast()),
            &mut bi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bmp.into());
        if lines == 0 {
            return None;
        }
        // BGRA → RGBA, fully opaque (thumbnails carry no real alpha).
        for px in buf.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
        Some((buf, w, h))
    }
}

#[cfg(not(windows))]
pub fn thumbnail(_: &Path, _: i32) -> Option<(Vec<u8>, u32, u32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_across_game_folders() {
        let dir = std::env::temp_dir().join(format!("tzt-gallery-{}", std::process::id()));
        let game = dir.join("Elden Ring");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(dir.join("old.png"), b"x").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(game.join("new.mp4"), b"x").unwrap();
        std::fs::write(game.join("notes.txt"), b"x").unwrap();
        std::fs::write(game.join("empty.mp4"), b"").unwrap();
        let items = latest(&dir, 10);
        let names: Vec<_> = items
            .iter()
            .map(|i| i.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["new.mp4", "old.png"]);
        assert!(items[0].video);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
