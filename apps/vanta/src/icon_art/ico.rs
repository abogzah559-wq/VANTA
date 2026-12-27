//! Icon files: an `.ico` holding every size Windows asks for, and PNGs
//! for the VANTA bar.
//!
//! Sizes below 256 are 32-bit bitmaps with their mask, the 256 one a PNG:
//! the layout Windows' own icons have. Some shell paths give Windows'
//! blank page for an icon whose small sizes are PNG (`vanta-shell`'s
//! `icons`).

use super::canvas::Canvas;

/// The sizes in every icon written, largest first.
pub const SIZES: [u32; 10] = [256, 128, 96, 64, 48, 40, 32, 24, 20, 16];

/// The master at every size of [`SIZES`]: 256 made from the master, each
/// smaller one from the 256 one (as sharp, a quarter of the work).
#[must_use]
pub fn ladder(master: &Canvas) -> Vec<Canvas> {
    let big = master.resized(256, 256);
    SIZES
        .iter()
        .map(|&s| {
            if s == 256 {
                big.clone()
            } else {
                big.resized(s, s)
            }
        })
        .collect()
}

/// `c` as a PNG file; empty if it could not be written.
#[must_use]
pub fn png(c: &Canvas) -> Vec<u8> {
    let Some(img) = image::RgbaImage::from_raw(c.width, c.height, c.to_rgba8()) else {
        return Vec::new();
    };
    let mut buf = std::io::Cursor::new(Vec::new());
    if img.write_to(&mut buf, image::ImageFormat::Png).is_err() {
        return Vec::new();
    }
    buf.into_inner()
}

/// `c` as an icon's bitmap: its header, the colours bottom row first
/// (BGRA, straight alpha), then the mask of what is clear.
fn bitmap(c: &Canvas) -> Vec<u8> {
    let (w, h) = (c.width as usize, c.height as usize);
    let rgba = c.to_rgba8();
    let mask_row = w.div_ceil(32) * 4;
    let image = w * h * 4 + mask_row * h;
    let mut out = Vec::with_capacity(40 + image);
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(2 * h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(image as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]);
    for y in (0..h).rev() {
        for x in 0..w {
            let i = (y * w + x) * 4;
            out.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
        }
    }
    for y in (0..h).rev() {
        let mut row = vec![0u8; mask_row];
        for x in 0..w {
            if rgba[(y * w + x) * 4 + 3] == 0 {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

/// An `.ico` file holding `sizes` (square pictures, each at most 256).
#[must_use]
pub fn ico(sizes: &[Canvas]) -> Vec<u8> {
    let entries: Vec<(u32, Vec<u8>)> = sizes
        .iter()
        .map(|c| (c.width, if c.width >= 256 { png(c) } else { bitmap(c) }))
        .collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len() as u32;
    for (side, data) in &entries {
        let b = if *side >= 256 { 0 } else { *side as u8 };
        out.extend_from_slice(&[b, b, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &entries {
        out.extend_from_slice(data);
    }
    out
}

/// One picture of an `.ico`, as it is stored.
#[derive(Debug)]
pub struct Entry {
    pub picture: Canvas,
    /// Stored as a PNG; otherwise as a bitmap.
    pub png: bool,
}

/// The pictures an `.ico` file holds, in its order; `None` when it is not
/// an icon file this reads (32-bit bitmaps and PNGs).
#[must_use]
pub fn read(bytes: &[u8]) -> Option<Vec<Entry>> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(bytes.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |i: usize| Some(u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?));
    if u16_at(0)? != 0 || u16_at(2)? != 1 {
        return None;
    }
    let count = usize::from(u16_at(4)?);
    let mut out = Vec::with_capacity(count);
    for e in 0..count {
        let at = 6 + 16 * e;
        let size = u32_at(at + 8)? as usize;
        let offset = u32_at(at + 12)? as usize;
        let data = bytes.get(offset..offset.checked_add(size)?)?;
        if data.starts_with(b"\x89PNG") {
            let img = image::load_from_memory(data).ok()?.to_rgba8();
            let (w, h) = img.dimensions();
            out.push(Entry {
                picture: Canvas::from_rgba8(w, h, img.as_raw())?,
                png: true,
            });
            continue;
        }
        let i32_at = |i: usize| Some(i32::from_le_bytes(data.get(i..i + 4)?.try_into().ok()?));
        let (w, h2) = (i32_at(4)?, i32_at(8)?);
        let bits = u16::from_le_bytes(data.get(14..16)?.try_into().ok()?);
        if bits != 32 || w <= 0 || h2 <= 0 {
            return None;
        }
        let (w, h) = (w as usize, h2 as usize / 2);
        let colours = data.get(40..40 + w * h * 4)?;
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let s = ((h - 1 - y) * w + x) * 4;
                let d = (y * w + x) * 4;
                rgba[d..d + 4].copy_from_slice(&[
                    colours[s + 2],
                    colours[s + 1],
                    colours[s],
                    colours[s + 3],
                ]);
            }
        }
        out.push(Entry {
            picture: Canvas::from_rgba8(w as u32, h as u32, &rgba)?,
            png: false,
        });
    }
    Some(out)
}
