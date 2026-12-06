//! Frame rates of the programs on screen.
//!
//! The `vanta-fps` service (`src/bin/service.rs`) runs as LocalSystem,
//! because only an elevated process may start an ETW session. It counts the
//! frames every program presents through DXGI (Direct3D 10–12, and Vulkan or
//! OpenGL games presented through DXGI) and Direct3D 9, and publishes the
//! rates in a small read-only shared memory block. The app reads it with
//! [`Reader`] and shows the rate of the program in the foreground.

pub mod stats;

/// Name of the shared memory block.
pub const MAPPING_NAME: &str = "Global\\VANTA-FPS";
/// The event a reader sets, about once a second, for as long as it wants
/// frame rates: the service measures only while it is being set.
pub const WANTED_NAME: &str = "Global\\VANTA-FPS-Wanted";
/// The service stops measuring this long after the event was last set.
pub const WANTED_FOR_MS: u64 = 4_000;
/// Marks a block written by this layout.
pub const MAGIC: u32 = 0x3354_4650; // "PFT3"
/// How many programs the block holds (the most recently active ones).
pub const MAX_APPS: usize = 32;

/// One program's frame rate.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AppFrames {
    /// Process id.
    pub pid: u32,
    /// Frames in the last second.
    pub fps: f32,
    /// Average time between frames over the last second, in milliseconds.
    pub frame_ms: f32,
    /// The rate the slowest 1 % of frames of the last 10 seconds ran at.
    pub low_1pct: f32,
    /// `GetTickCount64` of the last frame.
    pub last_frame_ms: u64,
}

/// The shared memory block. `seq` is odd while the writer is changing it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub magic: u32,
    pub seq: u32,
    /// `GetTickCount64` when written.
    pub written_ms: u64,
    pub count: u32,
    pub _reserved: u32,
    pub apps: [AppFrames; MAX_APPS],
}

impl Default for Block {
    fn default() -> Self {
        Self {
            magic: MAGIC,
            seq: 0,
            written_ms: 0,
            count: 0,
            _reserved: 0,
            apps: [AppFrames::default(); MAX_APPS],
        }
    }
}

impl Block {
    /// The entry for `pid`, if it presented a frame within the last
    /// `fresh_ms` before `now_ms`.
    pub fn find(&self, pid: u32, now_ms: u64, fresh_ms: u64) -> Option<AppFrames> {
        self.apps
            .iter()
            .take((self.count as usize).min(MAX_APPS))
            .find(|a| a.pid == pid && now_ms.saturating_sub(a.last_frame_ms) <= fresh_ms)
            .copied()
    }
}

#[cfg(windows)]
mod reader;
#[cfg(windows)]
pub use reader::{foreground_pid, Reader};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_has_no_hidden_padding() {
        assert_eq!(std::mem::size_of::<AppFrames>(), 24);
        assert_eq!(std::mem::size_of::<Block>(), 24 + 24 * MAX_APPS);
    }

    #[test]
    fn only_a_fresh_entry_is_found() {
        let mut b = Block {
            count: 2,
            ..Default::default()
        };
        b.apps[0] = AppFrames {
            pid: 7,
            fps: 144.0,
            last_frame_ms: 1_000,
            ..Default::default()
        };
        b.apps[1] = AppFrames {
            pid: 9,
            fps: 60.0,
            last_frame_ms: 5_000,
            ..Default::default()
        };
        assert_eq!(b.find(9, 5_500, 1_500).map(|a| a.fps), Some(60.0));
        assert_eq!(b.find(7, 5_500, 1_500), None);
        assert_eq!(b.find(3, 5_500, 1_500), None);
    }
}
