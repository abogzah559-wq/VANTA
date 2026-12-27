//! Windows' own thumbnail of a file, from the cache File Explorer shows, so
//! a video's picture costs nothing to make.
#![allow(unsafe_code)] // Win32 FFI below.

use std::path::Path;

/// Windows' thumbnail for a file, as RGBA, as File Explorer shows it; none
/// when Windows has no thumbnail of it (never its icon).
pub fn of(path: &Path, size: i32) -> Option<(Vec<u8>, u32, u32)> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK,
        SIIGBF_THUMBNAILONLY,
    };
    // SAFETY: COM on this thread; the bitmap is read into a sized buffer
    // and deleted; the DC is deleted.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let item: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let bmp = item
            .GetImage(
                SIZE { cx: size, cy: size },
                SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY,
            )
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
