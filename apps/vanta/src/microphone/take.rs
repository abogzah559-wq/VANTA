//! A take as the microphone's effect makes it (`06` M5, "Record and
//! compare"), on the same words with other settings. An engine without a
//! model does its work here; the models are in the effect's library alone,
//! which is asked for it.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use vanta_audio::keeper::{at_once, is_model, Kind};
use vanta_audio::link::SHAPE;
use vanta_audio::settings::Settings;
use vanta_audio::wav::Wav;
use windows::core::{s, PCWSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

/// `vanta_apo::models::VantaMicrophoneTake`.
type Take = unsafe extern "system" fn(u32, *const u32, u32, u32, *mut f32, usize) -> i32;

/// The effect's library while it is needed here.
struct Library(HMODULE);

impl Library {
    /// From its whole path, which nothing is searched for.
    #[allow(unsafe_code)]
    fn open(path: &Path) -> windows::core::Result<Library> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the path ends with a zero and outlives the call.
        unsafe { LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map(Library)
    }

    /// Its function, good for as long as this lives.
    #[allow(unsafe_code)]
    fn take(&self) -> Option<Take> {
        // SAFETY: the library is open, and this is its function's type.
        unsafe {
            GetProcAddress(self.0, s!("VantaMicrophoneTake"))
                .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, Take>(f))
        }
    }
}

impl Drop for Library {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: opened once, and the thread that was in it has ended.
        let _ = unsafe { FreeLibrary(self.0) };
    }
}

/// `sound` through the library's chain; false: it is as it was.
#[allow(unsafe_code)]
fn through(make: Take, set: Settings, take: &Wav, sound: &mut [f32]) -> bool {
    let words = set.words();
    let (samples, count) = (sound.as_mut_ptr(), sound.len());
    // SAFETY: as many words as `SHAPE` says, `count` samples, and both are
    // only its own until it returns.
    unsafe {
        make(
            SHAPE,
            words.as_ptr(),
            take.rate,
            take.channels.into(),
            samples,
            count,
        ) == 1
    }
}

/// `take` with `set`, the effect's `library` asked for a model's work. When
/// it is not there the engine without a model does it, as in the effect.
pub fn processed(library: &Path, take: &Wav, set: Settings) -> Wav {
    let mut samples = take.samples.clone();
    let whole = samples.len() - samples.len() % usize::from(take.channels.max(1));
    samples.truncate(whole);
    if is_model(set.engine) {
        let asked = Library::open(library).map(|library| {
            // A thread of its own, over before the library goes: what the
            // library keeps for a thread goes with that.
            library.take().is_some_and(|make| {
                let sound = &mut samples[..];
                std::thread::scope(|s| {
                    let work = s.spawn(move || through(make, set, take, sound));
                    work.join().unwrap_or(false)
                })
            })
        });
        match asked {
            Ok(true) => return Wav { samples, ..*take },
            Ok(false) => crate::log::info("the microphone's library made no take"),
            Err(e) => crate::log::error("the microphone's library", &e),
        }
    }
    let kind = Kind {
        rate: take.rate as usize,
        channels: take.channels.into(),
        block: take.rate as usize / 100,
    };
    at_once(kind, set, |_| None, &mut samples);
    Wav { samples, ..*take }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_audio::settings::{Engine, Profile};

    /// Silence, then a knock.
    fn knock() -> Wav {
        let mut samples = vec![0.0f32; 48_000];
        samples[20_000..20_010].fill(0.3);
        Wav {
            rate: 48_000,
            channels: 1,
            samples,
        }
    }

    #[test]
    fn what_is_processed_begins_with_the_same_word() {
        let take = knock();
        let nowhere = Path::new(r"C:\nowhere\vanta_apo.dll");
        let sound = Settings {
            on: true,
            engine: Engine::Off,
            ..Settings::RAW
        };
        let made = processed(nowhere, &take, sound);
        assert_eq!(made.samples.len(), take.samples.len());
        let first = |w: &Wav| w.samples.iter().position(|s| s.abs() > 0.05).unwrap();
        assert!(first(&made).abs_diff(first(&take)) <= 2);
        // With all a profile does it still is as long, and without the
        // library the engine without a model does its work.
        let all = Profile::Streaming.settings();
        assert_eq!(all.engine, Engine::Neural);
        let made = processed(nowhere, &take, all);
        assert_eq!(made.samples.len(), take.samples.len());
        let classic = Settings {
            engine: Engine::Classic,
            ..all
        };
        assert_eq!(made, processed(nowhere, &take, classic));
    }

    /// Something there that is no library of VANTA's.
    #[test]
    fn another_library_is_not_taken_for_it() {
        let system = std::env::var_os("SystemRoot").unwrap();
        let other = Path::new(&system).join(r"System32\version.dll");
        let library = Library::open(&other).unwrap();
        assert!(library.take().is_none());
        let made = processed(&other, &knock(), Profile::Chat.settings());
        assert_eq!(made.samples.len(), 48_000);
    }
}
