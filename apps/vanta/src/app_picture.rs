//! A picture given for one app's icon (`07` P1.4): a file of any format
//! Windows Imaging Component decodes here, an SVG, a program's, a
//! library's or a shortcut's icon, or what the clipboard holds.
//!
//! `#![allow(unsafe_code)]`: the clipboard and the files dropped on a
//! window.
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};

use resvg::{tiny_skia, usvg};
use windows::core::w;
use windows::Win32::Foundation::{HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

use crate::icon_art::{Canvas, MASTER};

/// The largest file read for a picture: a picture for an icon is far
/// smaller (Windows Imaging Component reads no more either).
const MAX_BYTES: u64 = 32 * 1024 * 1024;

/// The most pixels a picture may have: a large photo's.
const MAX_PIXELS: u64 = 100_000_000;

/// The side an icon is read at: Windows' largest.
const ICON: u32 = 256;

/// How many of a library's icons are looked at for one that shows
/// something.
const FIRST_ICONS: i32 = 16;

/// The files the file dialog offers as pictures: what Windows Imaging
/// Component decodes (HEIF and AVIF with their extensions), and SVG.
pub const PICTURES: [&str; 20] = [
    "png", "jpg", "jpeg", "jpe", "jfif", "bmp", "dib", "gif", "tif", "tiff", "webp", "heic",
    "heif", "avif", "ico", "jxr", "wdp", "hdp", "svg", "svgz",
];

/// The files whose icon is taken.
pub const ICONS: [&str; 3] = ["exe", "dll", "lnk"];

/// What was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Given {
    File(PathBuf),
    /// A picture's bytes, in a format Windows Imaging Component decodes, or
    /// an SVG.
    Bytes(Vec<u8>),
}

/// The picture given, no larger than the master. With COM on the thread.
#[must_use]
pub fn read(given: &Given) -> Option<Canvas> {
    let picture = match given {
        Given::File(path) => file(path),
        Given::Bytes(bytes) => bytes_of(bytes),
    }
    .filter(shows)?;
    if picture.width.max(picture.height) > MASTER {
        Some(picture.fitted(MASTER))
    } else {
        Some(picture)
    }
}

fn file(path: &Path) -> Option<Canvas> {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let text = path.to_str()?;
    let icon = match extension.as_str() {
        // A program's or a library's first icon that shows something, as
        // File Explorer shows a program (a library's first may be clear).
        "exe" | "dll" => (0..FIRST_ICONS)
            .filter_map(|i| vanta_shell::icons::load_icon_at(text, i, ICON).ok())
            .find(|icon| icon.bgra.as_chunks::<4>().0.iter().any(|p| p[3] > 0)),
        // What the shortcut shows: the icon it names, or its program's.
        "lnk" => vanta_shell::icons::load_icon(text, ICON, false).ok(),
        _ => {
            if std::fs::metadata(path).ok()?.len() > MAX_BYTES {
                return None;
            }
            return bytes_of(&std::fs::read(path).ok()?);
        }
    }?;
    Canvas::from_bgra8_premultiplied(icon.width, icon.height, &icon.bgra)
}

/// Whether anything of it shows: a clear picture is none.
fn shows(picture: &Canvas) -> bool {
    picture
        .to_rgba8()
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] > 0)
}

fn bytes_of(bytes: &[u8]) -> Option<Canvas> {
    raster(bytes).or_else(|| svg(bytes))
}

/// A picture Windows Imaging Component decodes; where a codec is missing
/// (WebP without its extension), the formats VANTA reads itself.
fn raster(bytes: &[u8]) -> Option<Canvas> {
    if let Some(image) = vanta_shell::imagery::picture(bytes, MASTER, MAX_PIXELS) {
        return Canvas::from_bgra8_premultiplied(image.width, image.height, &image.bgra);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(MAX_PIXELS * 4);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let rgba = reader.decode().ok()?.to_rgba8();
    Canvas::from_rgba8(rgba.width(), rgba.height(), rgba.as_raw())
}

/// An SVG (or SVGZ), drawn with its long edge the master's side. It reads
/// no file it names: a picture comes whole.
fn svg(bytes: &[u8]) -> Option<Canvas> {
    let options = usvg::Options {
        font_family: "Segoe UI".to_owned(),
        fontdb: crate::icon_fonts::fonts(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(bytes, &options).ok()?;
    let size = tree.size();
    let long = size.width().max(size.height());
    if !long.is_finite() || long <= 0.0 {
        return None;
    }
    let scale = MASTER as f32 / long;
    let side = |v: f32| ((v * scale).round() as u32).clamp(1, MASTER);
    let (width, height) = (side(size.width()), side(size.height()));
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // Premultiplied RGBA to premultiplied BGRA.
    let bgra: Vec<u8> = pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], p[3]])
        .collect();
    Canvas::from_bgra8_premultiplied(width, height, &bgra)
}

/// What the clipboard holds that may be a picture: a PNG, a bitmap, the
/// first of the files copied in File Explorer, or an SVG copied as its
/// text (an icon site's "Copy SVG"). On `window`'s thread.
#[must_use]
pub fn pasted(window: HWND) -> Option<Given> {
    let _open = Open::new(window)?;
    // SAFETY: the clipboard is open until `_open` drops; a format's data
    // is read while it is.
    unsafe {
        let png = RegisterClipboardFormatW(w!("PNG"));
        let bytes = |format: u32| -> Option<Vec<u8>> {
            IsClipboardFormatAvailable(format).ok()?;
            let handle = GetClipboardData(format).ok()?;
            global_bytes(HGLOBAL(handle.0))
        };
        let files = || -> Option<PathBuf> {
            IsClipboardFormatAvailable(CF_HDROP).ok()?;
            let handle = GetClipboardData(CF_HDROP).ok()?;
            // The clipboard's: read, not finished.
            files(HDROP(handle.0)).into_iter().next()
        };
        let text = || -> Option<String> {
            IsClipboardFormatAvailable(CF_UNICODETEXT).ok()?;
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let bytes = global_bytes(HGLOBAL(handle.0))?;
            let wide: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .take_while(|&u| u != 0)
                .collect();
            Some(String::from_utf16_lossy(&wide))
        };
        pick(
            (png != 0).then(|| bytes(png)).flatten(),
            bytes(CF_DIBV5),
            bytes(CF_DIB),
            files(),
        )
        .or_else(|| text().and_then(svg_text))
    }
}

/// Of what the clipboard holds, the picture taken: a PNG keeps its
/// transparency, a bitmap may not; files come last.
#[must_use]
pub fn pick(
    png: Option<Vec<u8>>,
    dibv5: Option<Vec<u8>>,
    dib: Option<Vec<u8>>,
    file: Option<PathBuf>,
) -> Option<Given> {
    png.map(Given::Bytes)
        .or_else(|| dibv5.as_deref().and_then(bitmap).map(Given::Bytes))
        .or_else(|| dib.as_deref().and_then(bitmap).map(Given::Bytes))
        .or_else(|| file.map(Given::File))
}

/// Text that is an SVG's markup, as its bytes.
#[must_use]
pub fn svg_text(text: String) -> Option<Given> {
    let start = text.trim_start();
    let svg = start.starts_with("<svg") || (start.starts_with("<?xml") && start.contains("<svg"));
    svg.then(|| Given::Bytes(start.as_bytes().to_vec()))
}

/// A clipboard bitmap (a `BITMAPINFO` and its pixels) as a `.bmp` file:
/// the file's header in front, which says where the pixels start.
#[must_use]
pub fn bitmap(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(dib.get(i..i + 4)?.try_into().ok()?));
    let u16_at = |i: usize| Some(u16::from_le_bytes(dib.get(i..i + 2)?.try_into().ok()?));
    let header = u32_at(0)?;
    if !(40..=124).contains(&header) || dib.len() < header as usize {
        return None;
    }
    let bits = u16_at(14)?;
    let compression = u32_at(16)?;
    let used = u32_at(32)?;
    // The masks after a plain header (BI_BITFIELDS, BI_ALPHABITFIELDS);
    // a larger header holds its own.
    let masks = match (header, compression) {
        (40, 3) => 12,
        (40, 6) => 16,
        _ => 0,
    };
    let colours = if used != 0 {
        used
    } else if bits <= 8 {
        1 << bits
    } else {
        0
    };
    let start = 14 + header + masks + colours.checked_mul(4)?;
    let size = u32::try_from(dib.len() + 14).ok()?;
    if start > size {
        return None;
    }
    let mut out = Vec::with_capacity(dib.len() + 14);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(dib);
    Some(out)
}

/// The files of a drop, in order; the drop is not let go.
#[must_use]
pub fn files(drop: HDROP) -> Vec<PathBuf> {
    let mut out = Vec::new();
    // SAFETY: a drop Windows handed over; each buffer is of the length
    // passed.
    unsafe {
        let n = DragQueryFileW(drop, u32::MAX, None);
        for i in 0..n {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
            let path = String::from_utf16_lossy(&buf[..got.min(len)]);
            if !path.is_empty() {
                out.push(PathBuf::from(path));
            }
        }
    }
    out
}

/// The clipboard's formats (winuser.h).
const CF_UNICODETEXT: u32 = 13;
const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;

/// The bytes of a clipboard format's memory, no more than a picture may
/// have.
///
/// # Safety
/// `global` is memory the open clipboard handed over.
unsafe fn global_bytes(global: HGLOBAL) -> Option<Vec<u8>> {
    // SAFETY: as the caller says; locked while it is read.
    unsafe {
        let size = GlobalSize(global);
        if size == 0 || size as u64 > MAX_BYTES {
            return None;
        }
        let p = GlobalLock(global).cast::<u8>();
        if p.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(p, size).to_vec();
        let _ = GlobalUnlock(global);
        Some(bytes)
    }
}

/// The clipboard, open until dropped.
struct Open;

impl Open {
    fn new(window: HWND) -> Option<Self> {
        // SAFETY: opened here, closed in `drop`.
        unsafe { OpenClipboard(Some(window)) }.ok().map(|()| Open)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: opened by this thread in `new`.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

#[cfg(test)]
mod tests;
