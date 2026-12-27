use std::path::PathBuf;

use super::*;
use crate::app_apply::tests::{link, system};
use crate::desktop_icons::Com;

/// A clear folder of its own under the temporary folder.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vanta-app-picture-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The colour (8-bit sRGB, straight) and alpha at `(x, y)`.
fn at(c: &Canvas, x: u32, y: u32) -> [u8; 4] {
    let rgba = c.to_rgba8();
    let i = ((y * c.width + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

const WIDE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10">
<rect width="10" height="10" fill="#ff0000"/><rect x="10" width="10" height="10" fill="#0000ff"/>
</svg>"##;

#[test]
fn an_svg_is_drawn_at_the_master_s_size_its_shape_kept() {
    let c = read(&Given::Bytes(WIDE.as_bytes().to_vec())).unwrap();
    assert_eq!((c.width, c.height), (MASTER, MASTER / 2));
    assert_eq!(at(&c, 100, 100), [255, 0, 0, 255]);
    assert_eq!(at(&c, MASTER - 100, 100), [0, 0, 255, 255]);
}

/// `data` in a gzip file whose one block is stored.
fn gzip(data: &[u8]) -> Vec<u8> {
    let crc = data.iter().fold(!0u32, |mut c, &b| {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 == 1 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
        }
        c
    }) ^ !0;
    let len = u16::try_from(data.len()).unwrap();
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
    out.push(1);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&(!len).to_le_bytes());
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

#[test]
fn a_compressed_svg_is_read_from_its_file() {
    let dir = folder("svgz");
    let path = dir.join("wide.svgz");
    std::fs::write(&path, gzip(WIDE.as_bytes())).unwrap();
    let c = read(&Given::File(path)).unwrap();
    assert_eq!((c.width, c.height), (MASTER, MASTER / 2));
    assert_eq!(at(&c, 100, 100), [255, 0, 0, 255]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_svg_reads_no_file_it_names() {
    let dir = folder("named");
    let inner = dir.join("inner.svg");
    std::fs::write(&inner, WIDE).unwrap();
    let outer = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10">
<rect width="1" height="1" fill="#00ff00"/>
<image href="{}" width="20" height="10"/></svg>"##,
        inner.display()
    );
    let c = read(&Given::Bytes(outer.into_bytes())).unwrap();
    // Its own square shows; the file it names does not.
    assert_eq!(at(&c, 10, 10), [0, 255, 0, 255]);
    assert_eq!(at(&c, 100, 100)[3], 0);
    assert_eq!(at(&c, MASTER - 100, 100)[3], 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_picture_is_read_from_its_file_no_larger_than_the_master() {
    let _com = Com::new();
    let dir = folder("png");
    let path = dir.join("large.png");
    let mut big = image::RgbaImage::from_pixel(2000, 1000, image::Rgba([0, 128, 0, 255]));
    big.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
    big.save(&path).unwrap();
    let c = read(&Given::File(path)).unwrap();
    // Made smaller to the master, its long edge; never larger.
    assert_eq!(c.width.max(c.height), MASTER);
    let small = dir.join("small.bmp");
    image::RgbImage::from_pixel(40, 30, image::Rgb([200, 0, 0]))
        .save(&small)
        .unwrap();
    let s = read(&Given::File(small)).unwrap();
    assert_eq!((s.width, s.height), (40, 30));
    assert_eq!(at(&s, 10, 10), [200, 0, 0, 255]);
    assert!(read(&Given::Bytes(b"no picture".to_vec())).is_none());
    // A picture with nothing on it is none either.
    let clear = dir.join("clear.png");
    image::RgbaImage::new(8, 8).save(&clear).unwrap();
    assert!(read(&Given::File(clear)).is_none());
    assert!(read(&Given::File(dir.join("missing.png"))).is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_program_a_library_and_a_shortcut_give_their_icon() {
    let _com = Com::new();
    let dir = folder("icons");
    let program = system("notepad.exe");
    let exe = read(&Given::File(PathBuf::from(&program))).unwrap();
    // Its first two icons are clear: the first that shows something.
    let dll = read(&Given::File(PathBuf::from(system("imageres.dll")))).unwrap();
    let third = vanta_shell::icons::load_icon_at(&system("imageres.dll"), 2, ICON).unwrap();
    assert_eq!(dll.to_rgba8(), {
        let c = Canvas::from_bgra8_premultiplied(ICON, ICON, &third.bgra).unwrap();
        c.to_rgba8()
    });
    let at_link = dir.join("Notepad.lnk");
    link(&at_link, &program);
    let lnk = read(&Given::File(at_link)).unwrap();
    for c in [&exe, &dll, &lnk] {
        assert_eq!((c.width, c.height), (ICON, ICON));
        assert!(c.to_rgba8().as_chunks::<4>().0.iter().any(|p| p[3] > 0));
    }
    // The shortcut's is its program's: no arrow on it.
    let (a, b) = (exe.to_rgba8(), lnk.to_rgba8());
    let apart = a
        .iter()
        .zip(&b)
        .filter(|(x, y)| x.abs_diff(**y) > 8)
        .count();
    assert!(apart * 100 < a.len(), "{apart} of {} apart", a.len());
    let _ = std::fs::remove_dir_all(dir);
}

/// A 2x1 bitmap as the clipboard holds it: blue then half-clear red.
fn dib(header: u32) -> Vec<u8> {
    let mut d = Vec::new();
    d.extend_from_slice(&header.to_le_bytes());
    d.extend_from_slice(&2i32.to_le_bytes());
    d.extend_from_slice(&1i32.to_le_bytes());
    d.extend_from_slice(&1u16.to_le_bytes());
    d.extend_from_slice(&32u16.to_le_bytes());
    // BI_BITFIELDS, its masks in the header or after it.
    d.extend_from_slice(&3u32.to_le_bytes());
    d.extend_from_slice(&8u32.to_le_bytes());
    d.extend_from_slice(&[0; 16]);
    let masks = [0x00FF_0000u32, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000];
    let take = if header == 40 { 3 } else { 4 };
    for m in &masks[..take] {
        d.extend_from_slice(&m.to_le_bytes());
    }
    d.resize(if header == 40 { 52 } else { header as usize }, 0);
    // Blue, opaque; red, half clear (premultiplied is not asked for).
    d.extend_from_slice(&[255, 0, 0, 255, 0, 0, 255, 128]);
    d
}

#[test]
fn a_clipboard_bitmap_reads_as_a_bmp_file() {
    let _com = Com::new();
    let v5 = read(&Given::Bytes(bitmap(&dib(124)).unwrap())).unwrap();
    assert_eq!((v5.width, v5.height), (2, 1));
    assert_eq!(at(&v5, 0, 0), [0, 0, 255, 255]);
    let plain = read(&Given::Bytes(bitmap(&dib(40)).unwrap())).unwrap();
    assert_eq!((plain.width, plain.height), (2, 1));
    assert_eq!(&at(&plain, 0, 0)[..3], &[0, 0, 255]);
    assert_eq!(&at(&plain, 1, 0)[..3], &[255, 0, 0]);
    // Not a bitmap: none.
    assert!(bitmap(&[1, 2, 3]).is_none());
    assert!(bitmap(&[0; 39]).is_none());
}

#[test]
fn a_png_on_the_clipboard_comes_before_a_bitmap_and_files_last() {
    let png = vec![1u8];
    let one = dib(40);
    let file = PathBuf::from("x.png");
    assert_eq!(
        pick(
            Some(png.clone()),
            Some(one.clone()),
            None,
            Some(file.clone())
        ),
        Some(Given::Bytes(png))
    );
    assert_eq!(
        pick(None, None, Some(one.clone()), Some(file.clone())),
        Some(Given::Bytes(bitmap(&one).unwrap()))
    );
    assert_eq!(
        pick(None, None, None, Some(file.clone())),
        Some(Given::File(file))
    );
    assert_eq!(pick(None, None, None, None), None);
}

#[test]
fn an_svg_copied_as_text_is_a_picture_and_other_text_is_not() {
    let given = svg_text(format!("\n  {WIDE}")).unwrap();
    let c = read(&given).unwrap();
    assert_eq!((c.width, c.height), (MASTER, MASTER / 2));
    let xml = format!("<?xml version=\"1.0\"?>{WIDE}");
    assert!(svg_text(xml).is_some());
    assert_eq!(svg_text("a note about <svg>".to_owned()), None);
    assert_eq!(svg_text("<?xml version=\"1.0\"?><html/>".to_owned()), None);
}
