//! A picture as Media Foundation hands it over: a texture on the graphics
//! card, or lines in memory.

use super::fail;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFDXGIBuffer, IMFMediaBuffer, IMFSample,
};

/// The texture it is, and which of an array of them; `None`: it is in
/// memory.
pub fn on_card(picture: &IMFSample) -> Result<Option<(ID3D11Texture2D, u32)>> {
    // SAFETY: a live sample; the texture is taken over with its count.
    unsafe {
        let Ok(own) = picture.GetBufferByIndex(0)?.cast::<IMFDXGIBuffer>() else {
            return Ok(None);
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        own.GetResource(
            &ID3D11Texture2D::IID,
            std::ptr::from_mut(&mut texture).cast(),
        )?;
        let texture = texture.ok_or_else(|| fail("no picture"))?;
        Ok(Some((texture, own.GetSubresourceIndex()?)))
    }
}

/// Copies `count` lines of `long` bytes each, one after the other; line `y`
/// is the picture's `line(y)`. `pitch`: how far one of its lines is from the
/// next where the memory does not say it itself (less than zero: the last
/// one is first).
///
/// The picture has all the lines `line` gives, of `long` bytes at the least.
pub fn lines(
    picture: &IMFSample,
    pitch: isize,
    (long, count): (usize, usize),
    line: impl Fn(usize) -> usize,
) -> Result<Vec<u8>> {
    let mut px = vec![0u8; long * count];
    let mut take = |from: *const u8, pitch: isize| {
        for (y, row) in px.chunks_exact_mut(long).enumerate() {
            // SAFETY: a line of the locked picture, as promised above.
            unsafe {
                let own = from.offset(line(y) as isize * pitch);
                std::ptr::copy_nonoverlapping(own, row.as_mut_ptr(), long);
            }
        }
    };
    // SAFETY: the memory is read only while it is locked.
    unsafe {
        let buffer: IMFMediaBuffer = picture.GetBufferByIndex(0)?;
        if let Ok(flat) = buffer.cast::<IMF2DBuffer>() {
            let (mut from, mut pitch) = (std::ptr::null_mut(), 0);
            flat.Lock2D(&mut from, &mut pitch)?;
            take(from, pitch as isize);
            flat.Unlock2D()?;
            return Ok(px);
        }
        let (mut from, mut there) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut from, None, Some(&mut there))?;
        let last = (0..count).map(&line).max().unwrap_or(0);
        let whole = there as usize >= last * pitch.unsigned_abs() + long;
        if whole && pitch < 0 {
            // The first line is the last in memory.
            let lines = there as isize / -pitch;
            take(from.offset((1 - lines) * pitch), pitch);
        } else if whole {
            take(from, pitch);
        }
        buffer.Unlock()?;
        if whole {
            Ok(px)
        } else {
            Err(fail("a picture came in part"))
        }
    }
}
