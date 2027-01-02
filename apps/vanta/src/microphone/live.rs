//! Whether the microphone's sound goes through the effect now (`06` M1):
//! the page of memory the effect in Windows' audio engine keeps
//! ([`vanta_audio::link`]). Windows loads the effect only while a program
//! listens to the microphone, so the proof is to listen for a moment, as
//! any program does. What is heard is not looked at.
#![allow(unsafe_code)]

use std::time::{Duration, Instant};

use vanta_audio::link::{self, Beat, Page};
use windows::core::{HRESULT, HSTRING};
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED, HANDLE};
use windows::Win32::Media::Audio::AUDCLNT_E_DEVICE_IN_USE;
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, FILE_MAP_WRITE,
    MEMORY_MAPPED_VIEW_ADDRESS,
};

use super::hear::{Capture, Com};

/// Between two looks at the page.
const LOOK: Duration = Duration::from_millis(100);
/// Between two tries to open a microphone Windows is about to have again.
const AGAIN: Duration = Duration::from_millis(250);

/// The name as Windows has it. A test has no right to make what every
/// session sees: its own are this session's.
pub(super) fn named(name: &str) -> String {
    let everywhere = if cfg!(test) { "Local" } else { "Global" };
    name.replacen("Global", everywhere, 1)
}

/// The effect's page, opened by the app.
pub struct Live {
    mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: the page is atomics; the handle and the address are this
// process', not a thread's.
unsafe impl Send for Live {}

impl Live {
    /// The page for the microphone `guid`; none while no program listens to
    /// it, or without the effect.
    pub fn open(guid: &str) -> Option<Live> {
        let name = HSTRING::from(named(&link::name(guid)));
        let access = FILE_MAP_READ | FILE_MAP_WRITE;
        // SAFETY: the mapping is closed by `Live`; the view is as long as
        // the page or the call fails.
        let live = unsafe {
            let mapping = OpenFileMappingW(access.0, false, &name).ok()?;
            let view = MapViewOfFile(mapping, access, 0, 0, size_of::<Page>());
            Live { mapping, view }
        };
        (!live.view.Value.is_null() && live.page().is_ours()).then_some(live)
    }

    pub fn page(&self) -> &Page {
        // SAFETY: mapped as long as `self`, aligned (views begin at 64 KB),
        // long enough, and made of numbers any bytes are good for.
        unsafe { &*self.view.Value.cast::<Page>() }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        // SAFETY: both from `open`, given back once.
        unsafe {
            if !self.view.Value.is_null() {
                let _ = UnmapViewOfFile(self.view);
            }
            let _ = CloseHandle(self.mapping);
        }
    }
}

/// Why no sound went through the effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Silence {
    /// Windows does not have this microphone now.
    Gone,
    /// Windows lets no desktop program use the microphone (Settings,
    /// Privacy).
    Refused,
    /// Another program has it for itself.
    Taken,
    /// The microphone gave sound, and the effect was not in its way.
    NotLoaded,
}

impl Silence {
    fn of(code: HRESULT) -> Silence {
        match code {
            E_ACCESSDENIED => Silence::Refused,
            AUDCLNT_E_DEVICE_IN_USE => Silence::Taken,
            _ => Silence::Gone,
        }
    }
}

/// Listens to the microphone `guid` until the effect handles its sound, for
/// `most` at the longest. Blocks.
pub fn prove(guid: &str, most: Duration) -> Result<Beat, Silence> {
    let end = Instant::now() + most;
    let com = Com::begin();
    let mut why = Silence::Gone;
    let mut found = None;
    while found.is_none() && Instant::now() < end {
        match Capture::of(guid) {
            Ok(capture) => {
                found = until_handled(&capture, guid, end);
                why = Silence::NotLoaded;
            }
            // The audio service has only just begun, and may not have every
            // microphone yet.
            Err(e) => {
                why = Silence::of(e.code());
                std::thread::sleep(AGAIN);
            }
        }
    }
    drop(com);
    found.ok_or(why)
}

/// Whether Windows opens the microphone `guid`, within `most`. Blocks.
pub fn opens(guid: &str, most: Duration) -> bool {
    let end = Instant::now() + most;
    let com = Com::begin();
    let mut open = Capture::of(guid).is_ok();
    while !open && Instant::now() < end {
        std::thread::sleep(AGAIN);
        open = Capture::of(guid).is_ok();
    }
    drop(com);
    open
}

/// Until the effect handles what `capture` hears; what comes is thrown away.
fn until_handled(capture: &Capture, guid: &str, end: Instant) -> Option<Beat> {
    let mut before = None;
    let mut looked = Instant::now();
    while Instant::now() < end {
        if !capture.read(|_| ()) {
            return None;
        }
        if looked.elapsed() < LOOK {
            continue;
        }
        looked = Instant::now();
        // The page comes with the stream: looked for each time.
        let Some(live) = Live::open(guid) else {
            continue;
        };
        let now = live.page().beats();
        if let Some(beat) = before.and_then(|b| link::running(&b, &now)) {
            return Some(beat);
        }
        before = Some(now);
    }
    None
}
