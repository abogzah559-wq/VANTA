//! How the installer carries its files (`crate::files`): one zip, pressed
//! whole by Windows' own strongest compression (LZMS, `cabinet.dll`), at the
//! end of the program itself. Pressed whole, what several programs share
//! (the toolkit, its fonts) is carried once: 14 MB, where a zip of its own
//! takes 21.
//!
//! ```text
//! the program | the zip, pressed | its length (8 bytes) | MARK | a signature?
//! ```
//!
//! `cargo xtask package` writes it, `apps/vanta-setup` reads it.
//!
//! `#![allow(unsafe_code)]`: Windows' compression has no safe wrapper.
#![allow(unsafe_code)]

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use windows::core::{Error, Owned};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::Storage::Compression::{
    Compress, CreateCompressor, CreateDecompressor, Decompress, SetCompressorInformation,
    COMPRESSOR_HANDLE, COMPRESS_ALGORITHM_LZMS, COMPRESS_INFORMATION_CLASS_BLOCK_SIZE,
    DECOMPRESSOR_HANDLE,
};

/// After the length: these are VANTA's files.
const MARK: [u8; 8] = *b"VANTA\0F5";
/// How much is pressed as one: more than all files together.
const BLOCK: u32 = 64 << 20;
/// Nothing VANTA carries comes near it.
const LARGEST: usize = 256 << 20;
/// What a signature behind the files may take.
const BEHIND: u64 = 64 << 10;

/// `program` with `files` behind it; one that has some already is refused.
pub fn add(mut program: Vec<u8>, files: &[u8]) -> Result<Vec<u8>, String> {
    let last = &program[program.len().saturating_sub(BEHIND as usize)..];
    if behind(last, program.len() as u64).is_some() {
        return Err("the program carries files already".to_owned());
    }
    let pressed = press(files)?;
    program.extend_from_slice(&pressed);
    program.extend_from_slice(&(pressed.len() as u64).to_le_bytes());
    program.extend_from_slice(&MARK);
    Ok(program)
}

/// What [`add`] put behind the program at `path`; none when it carries
/// nothing.
pub fn carried(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let mut file = std::fs::File::open(path)?;
    let whole = file.metadata()?.len();
    let end = whole.saturating_sub(BEHIND);
    file.seek(SeekFrom::Start(end))?;
    let mut last = Vec::new();
    file.read_to_end(&mut last)?;
    let Some((from, length)) = behind(&last, whole) else {
        return Ok(None);
    };
    file.seek(SeekFrom::Start(from))?;
    let mut pressed = vec![0; length as usize];
    file.read_exact(&mut pressed)?;
    unpress(&pressed).map(Some)
}

/// Where what a program of `whole` bytes carries begins, and its length;
/// `last` is the program's end.
fn behind(last: &[u8], whole: u64) -> Option<(u64, u64)> {
    let at = last.windows(MARK.len()).rposition(|w| w == MARK)?;
    let length = last.get(at.checked_sub(8)?..at)?;
    let length = u64::from_le_bytes(length.try_into().ok()?);
    // The mark is also among the program's own words: then no length fits.
    let end = whole - last.len() as u64 + at as u64 - 8;
    let from = end.checked_sub(length)?;
    (length > 0 && length < LARGEST as u64).then_some((from, length))
}

fn press(data: &[u8]) -> Result<Vec<u8>, String> {
    let said = |e: Error| e.message();
    // SAFETY: the handle has one owner, which closes it; the buffers and
    // the block's size outlive the calls that read and write them.
    unsafe {
        let mut handle = COMPRESSOR_HANDLE::default();
        CreateCompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle).map_err(said)?;
        let handle = Owned::new(handle);
        SetCompressorInformation(
            *handle,
            COMPRESS_INFORMATION_CLASS_BLOCK_SIZE,
            std::ptr::from_ref(&BLOCK).cast(),
            size_of::<u32>(),
        )
        .map_err(said)?;
        // What does not get smaller takes a little more than it was.
        let mut out = vec![0u8; data.len() + data.len() / 8 + (64 << 10)];
        let mut length = 0;
        Compress(
            *handle,
            Some(data.as_ptr().cast()),
            data.len(),
            Some(out.as_mut_ptr().cast()),
            out.len(),
            &mut length,
        )
        .map_err(said)?;
        out.truncate(length);
        Ok(out)
    }
}

fn unpress(data: &[u8]) -> std::io::Result<Vec<u8>> {
    // SAFETY: as in `press`; the first call only asks for the size.
    unsafe {
        let mut handle = DECOMPRESSOR_HANDLE::default();
        CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle)?;
        let handle = Owned::new(handle);
        let mut length = 0;
        let from = Some(data.as_ptr().cast());
        match Decompress(*handle, from, data.len(), None, 0, Some(&mut length)) {
            Err(e) if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {}
            Err(e) => return Err(e.into()),
            Ok(()) => return Ok(Vec::new()),
        }
        if length > LARGEST {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut out = vec![0u8; length];
        let to = Some(out.as_mut_ptr().cast());
        Decompress(*handle, from, data.len(), to, out.len(), Some(&mut length))?;
        out.truncate(length);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something that presses well, and something that does not.
    fn files() -> Vec<u8> {
        let mut x = 7u32;
        let noise = (0..50_000).map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        });
        b"the same words "
            .repeat(9000)
            .into_iter()
            .chain(noise)
            .collect()
    }

    #[test]
    fn a_program_gives_back_what_it_carries_also_with_a_signature_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("setup.exe");
        let program = vec![0x4d; 70_000];
        let packed = add(program.clone(), &files()).unwrap();
        assert_eq!(packed[..70_000], program);
        assert!(packed.len() < 70_000 + files().len() / 2);
        std::fs::write(&path, &packed).unwrap();
        assert_eq!(carried(&path).unwrap(), Some(files()));
        assert!(add(packed.clone(), b"more").is_err());
        std::fs::write(&path, [packed, vec![0x30; 9000]].concat()).unwrap();
        assert_eq!(carried(&path).unwrap(), Some(files()));
    }

    #[test]
    fn a_program_that_carries_nothing_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("uninstall.exe");
        let mut program = vec![0x4d; 70_000];
        std::fs::write(&path, &program).unwrap();
        assert_eq!(carried(&path).unwrap(), None);
        // The mark as one of its own words.
        program[69_000..69_008].copy_from_slice(&MARK);
        std::fs::write(&path, &program).unwrap();
        assert_eq!(carried(&path).unwrap(), None);
        std::fs::write(&path, MARK).unwrap();
        assert_eq!(carried(&path).unwrap(), None);
        std::fs::write(&path, b"").unwrap();
        assert_eq!(carried(&path).unwrap(), None);
    }

    #[test]
    fn files_cut_short_are_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("setup.exe");
        let pressed = press(&files()).unwrap();
        let mut short = pressed[..pressed.len() / 2].to_vec();
        short.extend_from_slice(&(short.len() as u64).to_le_bytes());
        short.extend_from_slice(&MARK);
        std::fs::write(&path, &short).unwrap();
        assert!(carried(&path).is_err());
    }
}
