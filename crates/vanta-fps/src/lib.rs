//! Frame rates of the programs on screen.
//!
//! The `vanta-fps` service (`apps/vanta-fps`) runs as LocalSystem,
//! because only an elevated process may start an ETW session. It counts the
//! frames every program presents through DXGI (Direct3D 10–12, and Vulkan or
//! OpenGL games presented through DXGI) and Direct3D 9, and publishes the
//! rates in a small read-only shared memory block. The app reads it with
//! [`Reader`] and shows the rate of the program in the foreground.
//!
//! While a reader also asks for them ([`Reader::want_modes`]: the
//! self-test, diagnostics), the service follows the graphics kernel's and
//! Win32k's events too, and tells each program's present mode
//! ([`modes`]).
//!
//! It reads the processor's temperature and power too, for the same
//! reason: the PawnIO driver opens only for SYSTEM and administrators, and
//! VANTA runs as neither ([`processor`]).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod cpu_sensors;
#[cfg(windows)]
pub mod memory;
pub mod modes;
pub mod processor;
pub mod stats;

pub use modes::PresentMode;

/// Name of the shared memory block.
pub const MAPPING_NAME: &str = "Global\\VANTA-FPS";
/// The event a reader sets, about once a second, for as long as it wants
/// frame rates: the service measures only while it is being set.
pub const WANTED_NAME: &str = "Global\\VANTA-FPS-Wanted";
/// The service stops measuring this long after the event was last set.
pub const WANTED_FOR_MS: u64 = 4_000;
/// The event a reader sets, as [`WANTED_NAME`], while it wants present
/// modes as well: the service then follows the events they are read from.
pub const MODES_WANTED_NAME: &str = "Global\\VANTA-FPS-Modes";
/// In development builds, `VANTA_FPS_INSTANCE` names a service of its own
/// (a console run of `vanta-fps`) and the readers that read it, beside an
/// installed service, which keeps its own names and is never touched.
pub const INSTANCE_VAR: &str = "VANTA_FPS_INSTANCE";

/// `base` (a mapping's, an event's or the trace session's name) as this
/// process uses it (see [`INSTANCE_VAR`]).
pub fn object_name(base: &str) -> String {
    let instance = if cfg!(debug_assertions) {
        std::env::var(INSTANCE_VAR).unwrap_or_default()
    } else {
        String::new()
    };
    if instance.is_empty() {
        base.to_string()
    } else {
        format!("{base}-{instance}")
    }
}

/// Marks a block written by this layout.
pub const MAGIC: u32 = 0x3454_4650; // "PFT4"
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
    /// Its [`PresentMode`] over the last second, as a number (0 while
    /// modes are not followed).
    pub mode: u32,
    /// The standard deviation of the times between its frames over the
    /// last second, in milliseconds.
    pub frame_sd: f32,
}

impl AppFrames {
    pub fn present_mode(&self) -> PresentMode {
        PresentMode::from_u32(self.mode)
    }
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

// SAFETY: `repr(C)`; `magic`, `seq` and `written_ms` first, as a `Head`;
// no padding (a test below), numbers only.
#[cfg(windows)]
#[allow(unsafe_code)]
unsafe impl memory::Page for Block {
    const NAME: &'static str = MAPPING_NAME;
    const MAGIC: u32 = MAGIC;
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
        assert_eq!(std::mem::size_of::<AppFrames>(), 32);
        assert_eq!(std::mem::size_of::<Block>(), 24 + 32 * MAX_APPS);
    }

    #[test]
    fn a_development_run_names_its_own_objects() {
        std::env::remove_var(INSTANCE_VAR);
        assert_eq!(object_name(MAPPING_NAME), MAPPING_NAME);
        std::env::set_var(INSTANCE_VAR, "lab");
        let named = object_name(MAPPING_NAME);
        std::env::remove_var(INSTANCE_VAR);
        if cfg!(debug_assertions) {
            assert_eq!(named, "Global\\VANTA-FPS-lab");
        } else {
            assert_eq!(
                named, MAPPING_NAME,
                "a release build keeps the service's names"
            );
        }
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
