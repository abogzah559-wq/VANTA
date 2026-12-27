//! On-disk cache for apps' icons and names, by app and size (`04` S1.4). A
//! port of Muelle 0.1.34's `crates/muelle-shell/src/icon_cache.rs` (MIT),
//! with its tests; what is read on a miss is the caller's (the bar's
//! sources), and its browser profiles' avatars are not ported.
//!
//! Getting these from the Windows shell takes 10–250 ms per app (loading
//! shell extensions or opening Store packages); reading them from disk takes
//! under 1 ms. Each entry has a validity stamp:
//! - files use their modification time, which changes when an app is
//!   updated;
//! - folders (whose timestamps change whenever a file is added) and shell
//!   items without files (Store apps) use the current day, so they are
//!   refreshed at most once per day.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::icons::IconImage;

/// Changed when icons are read differently, so entries from before are read
/// again.
const MAGIC: &[u8; 4] = b"VIC1";
const HEADER_LEN: usize = 4 + 8 + 4 + 4 + 4;
const SECONDS_PER_DAY: u64 = 86_400;

/// An app's name and its icon at one size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppVisual {
    pub name: String,
    pub icon: IconImage,
}

#[derive(Debug)]
pub struct IconCache {
    folder: PathBuf,
}

impl IconCache {
    #[must_use]
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// The cache in VANTA's folder for what it can make again:
    /// `<local>\cache\icons` (`%LOCALAPPDATA%\VANTA` beside the icons VANTA
    /// makes for apps, which are not a cache).
    #[must_use]
    pub fn in_local_dir() -> Option<Self> {
        Some(Self::new(
            vanta_core::paths::local_dir()?.join("cache").join("icons"),
        ))
    }

    /// `key`'s icon at `size` pixels and its name, from the cache while
    /// `stamp` is the one it was saved with, or else what `read` gives,
    /// saved for next time. Nothing is saved when `read` has nothing: it is
    /// asked again next time.
    pub fn get(
        &self,
        key: &str,
        size: u32,
        stamp: u64,
        read: impl FnOnce() -> Option<AppVisual>,
    ) -> Option<AppVisual> {
        let path = self.entry_path(key, size);
        if let Some(cached) = fs::read(&path).ok().and_then(|bytes| decode(&bytes, stamp)) {
            if cached.icon.width == size {
                return Some(cached);
            }
        }
        let visual = read()?;
        // An unwritable cache only makes the next start slower.
        let _ = fs::create_dir_all(&self.folder);
        let _ = fs::write(&path, encode(&visual, stamp));
        Some(visual)
    }

    fn entry_path(&self, id: &str, size: u32) -> PathBuf {
        let mut hasher = DefaultHasher::new();
        id.hash(&mut hasher);
        self.folder
            .join(format!("{:016x}-{size}.bin", hasher.finish()))
    }
}

/// Validity of what `id` (a file, or a shell item without one) gives: its
/// modification time, or the current day.
#[must_use]
pub fn stamp_of(id: &str) -> u64 {
    let since_epoch = |time: SystemTime| {
        time.duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs())
    };
    match fs::metadata(Path::new(id)) {
        Ok(meta) if meta.is_file() => meta.modified().map_or(0, since_epoch),
        _ => since_epoch(SystemTime::now()) / SECONDS_PER_DAY,
    }
}

/// Validity of an icon read from `file,index`: changes when another icon is
/// chosen or the file is updated. It never equals a day number.
#[must_use]
pub fn location_stamp(file: &str, index: i32) -> u64 {
    let mut hasher = DefaultHasher::new();
    (file.to_lowercase(), index, stamp_of(file)).hash(&mut hasher);
    hasher.finish() | (1 << 63)
}

/// Validity of what several stamps give together, in order.
#[must_use]
pub fn stamps(each: impl IntoIterator<Item = u64>) -> u64 {
    let mut hasher = DefaultHasher::new();
    for stamp in each {
        stamp.hash(&mut hasher);
    }
    hasher.finish()
}

fn encode(visual: &AppVisual, stamp: u64) -> Vec<u8> {
    let name = visual.name.as_bytes();
    let mut bytes = Vec::with_capacity(HEADER_LEN + name.len() + visual.icon.bgra.len());
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&stamp.to_le_bytes());
    bytes.extend_from_slice(&visual.icon.width.to_le_bytes());
    bytes.extend_from_slice(&visual.icon.height.to_le_bytes());
    bytes.extend_from_slice(&(name.len() as u32).to_le_bytes());
    bytes.extend_from_slice(name);
    bytes.extend_from_slice(&visual.icon.bgra);
    bytes
}

fn decode(bytes: &[u8], expected_stamp: u64) -> Option<AppVisual> {
    let (header, rest) = bytes.split_at_checked(HEADER_LEN)?;
    let (magic, header) = header.split_first_chunk::<4>()?;
    let (stamp, header) = header.split_first_chunk::<8>()?;
    let (width, header) = header.split_first_chunk::<4>()?;
    let (height, header) = header.split_first_chunk::<4>()?;
    let (name_len, _) = header.split_first_chunk::<4>()?;
    if magic != MAGIC || u64::from_le_bytes(*stamp) != expected_stamp {
        return None;
    }

    let (width, height) = (u32::from_le_bytes(*width), u32::from_le_bytes(*height));
    let (name, bgra) = rest.split_at_checked(u32::from_le_bytes(*name_len) as usize)?;
    let pixel_len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if bgra.len() != pixel_len {
        return None;
    }
    Some(AppVisual {
        name: String::from_utf8(name.to_vec()).ok()?,
        icon: IconImage {
            width,
            height,
            bgra: bgra.to_vec(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> AppVisual {
        AppVisual {
            name: "File Explorer".into(),
            icon: IconImage {
                width: 2,
                height: 2,
                bgra: (0..16).collect(),
            },
        }
    }

    #[test]
    fn decode_should_return_what_encode_stored() {
        assert_eq!(decode(&encode(&sample(), 7), 7), Some(sample()));
    }

    #[test]
    fn decode_should_reject_a_stale_entry() {
        assert_eq!(decode(&encode(&sample(), 7), 8), None);
    }

    #[test]
    fn decode_should_reject_a_truncated_entry() {
        let bytes = encode(&sample(), 7);
        assert_eq!(decode(&bytes[..bytes.len() - 1], 7), None);
    }

    #[test]
    fn decode_should_reject_another_format() {
        let mut bytes = encode(&sample(), 7);
        bytes[0] = b'X';
        assert_eq!(decode(&bytes, 7), None);
    }

    #[test]
    fn decode_should_reject_dimensions_that_overflow() {
        let mut bytes = encode(&sample(), 7);
        bytes[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        bytes[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(decode(&bytes, 7), None);
    }

    #[test]
    fn stamp_of_should_follow_file_modification_time() {
        let file = std::env::temp_dir().join(format!("vanta-stamp-{}", std::process::id()));
        let _ = fs::write(&file, b"x");
        let expected = fs::metadata(&file)
            .and_then(|meta| meta.modified())
            .map_or(0, |time| {
                time.duration_since(UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_secs())
            });
        let stamp = stamp_of(&file.to_string_lossy());
        let _ = fs::remove_file(&file);
        assert_eq!(stamp, expected);
    }

    #[test]
    fn an_entry_is_read_once_and_then_kept_until_its_stamp_changes() {
        let folder = std::env::temp_dir().join(format!("vanta-icon-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let cache = IconCache::new(folder.clone());
        let mut reads = 0;
        let mut read = || {
            reads += 1;
            Some(sample())
        };
        assert_eq!(cache.get("app", 2, 7, &mut read), Some(sample()));
        assert_eq!(cache.get("app", 2, 7, &mut read), Some(sample()));
        // Another size, another stamp: read again.
        assert_eq!(
            cache.get("app", 3, 7, &mut read).map(|v| v.icon.width),
            Some(2)
        );
        assert_eq!(cache.get("app", 2, 8, &mut read), Some(sample()));
        // Nothing read: nothing kept, asked again.
        assert_eq!(cache.get("none", 2, 7, || None), None);
        assert!(!cache.entry_path("none", 2).exists());
        // An entry of another size than asked is never given (size 3 was
        // saved with a 2-pixel icon): read each time.
        assert_eq!(
            cache.get("app", 3, 7, &mut read).map(|v| v.icon.width),
            Some(2)
        );
        let _ = fs::remove_dir_all(&folder);
        assert_eq!(reads, 4);
        assert_eq!(stamps([1, 2]), stamps([1, 2]));
        assert_ne!(stamps([1, 2]), stamps([2, 1]));
    }
}
