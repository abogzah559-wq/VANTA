//! The app's side of the page it shares with the effect (`06` M2): the
//! settings go there, the meters come from it.
//!
//! The effect makes the page when a program begins to listen to the
//! microphone, and says so with an event the app waits for on a thread of
//! its own ([`vanta_audio::link::HERE`]); nothing looks again and again.
//! From then on the app keeps the page open, and the next program's effect
//! finds the settings in it. When VANTA ends the effect is told to hand the
//! sound on as it comes.
#![allow(unsafe_code)]

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use vanta_audio::link::{Page, HERE};
use vanta_audio::settings::{Settings, Words};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL, WAIT_OBJECT_0};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE};

use super::live::{self, Live};

/// Who may use the event: whoever made it, and the services' account the
/// audio engine runs as (it may only set it).
const WHO: PCWSTR = w!("D:P(A;;GA;;;OW)(A;;GA;;;SY)(A;;0x2;;;LS)");

struct Event(HANDLE);

// SAFETY: an event is any thread's.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Event {
    /// One of this process'.
    fn own() -> Result<Event> {
        // SAFETY: a new event, set back by whoever waits.
        unsafe { CreateEventW(None, false, false, None) }.map(Event)
    }

    /// The one the effect sets.
    fn here() -> Result<Event> {
        let name = HSTRING::from(live::named(HERE));
        let mut who = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the descriptor is freed once, after the only call that
        // takes it.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                WHO,
                SDDL_REVISION_1,
                &mut who,
                None,
            )?;
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: who.0,
                bInheritHandle: false.into(),
            };
            let event = CreateEventW(Some(&attributes), false, false, &name);
            LocalFree(Some(HLOCAL(who.0)));
            event.map(Event)
        }
    }

    fn set(&self) {
        // SAFETY: open as long as this is.
        let _ = unsafe { SetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: made above, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The page, wherever it is.
enum Held {
    Windows(Live),
    /// Tests: the effect's part is played by the test.
    Here(Arc<Page>),
}

impl Held {
    fn page(&self) -> &Page {
        match self {
            Held::Windows(live) => live.page(),
            Held::Here(page) => page,
        }
    }
}

struct Shared {
    words: Mutex<Words>,
    live: Mutex<Option<Held>>,
    stop: Event,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The settings of one microphone, sent to its effect as long as this
/// lives.
pub struct Desk {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Desk {
    /// For the microphone `guid`. `came` is called, on a thread of its own,
    /// when its page is there for the first time.
    pub fn new(
        guid: String,
        settings: &Settings,
        came: impl FnOnce() + Send + 'static,
    ) -> Result<Desk> {
        let here = Event::here()?;
        let shared = Arc::new(Shared {
            words: Mutex::new(settings.words()),
            live: Mutex::new(None),
            stop: Event::own()?,
        });
        let theirs = Arc::clone(&shared);
        let work = move || loop {
            let here = &here;
            // The event was there before this looks: nothing is missed.
            if let Some(live) = Live::open(&guid) {
                let words = lock(&theirs.words);
                live.page().send(&words);
                *lock(&theirs.live) = Some(Held::Windows(live));
                drop(words);
                came();
                return;
            }
            // SAFETY: both events live as long as this thread.
            let woken =
                unsafe { WaitForMultipleObjects(&[theirs.stop.0, here.0], false, INFINITE) };
            if woken == WAIT_OBJECT_0 {
                return;
            }
        };
        let named = std::thread::Builder::new().name("vanta-microphone-desk".into());
        let thread = named.spawn(work).map_err(windows::core::Error::from)?;
        Ok(Desk {
            shared,
            thread: Some(thread),
        })
    }

    /// With a page of the test's own.
    pub fn with(page: Arc<Page>, settings: &Settings) -> Result<Desk> {
        page.send(&settings.words());
        Ok(Desk {
            shared: Arc::new(Shared {
                words: Mutex::new(settings.words()),
                live: Mutex::new(Some(Held::Here(page))),
                stop: Event::own()?,
            }),
            thread: None,
        })
    }

    /// Other settings, heard within a block of sound.
    pub fn send(&self, settings: &Settings) {
        let mut words = lock(&self.shared.words);
        *words = settings.words();
        if let Some(live) = &*lock(&self.shared.live) {
            live.page().send(&words);
        }
    }

    /// The page, once a program has listened to the microphone.
    pub fn page<T>(&self, look: impl FnOnce(&Page) -> T) -> Option<T> {
        self.shared.page(look)
    }

    /// The page for another thread.
    pub fn look(&self) -> Look {
        Look(Arc::clone(&self.shared))
    }
}

/// The page as another thread sees it ([`Desk::look`]).
pub struct Look(Arc<Shared>);

impl Look {
    pub fn page<T>(&self, look: impl FnOnce(&Page) -> T) -> Option<T> {
        self.0.page(look)
    }
}

impl Shared {
    fn page<T>(&self, look: impl FnOnce(&Page) -> T) -> Option<T> {
        lock(&self.live).as_ref().map(|l| look(l.page()))
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.shared.stop.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.send(&Settings::RAW);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;
    use vanta_audio::settings::Profile;
    use windows::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, FILE_MAP_WRITE, PAGE_READWRITE,
    };
    use windows::Win32::System::Threading::{OpenEventW, EVENT_MODIFY_STATE};

    /// The page as the effect makes it; it stays for the test's length.
    fn effect_makes(guid: &str) -> (&'static Page, HANDLE) {
        let name = HSTRING::from(live::named(&vanta_audio::link::name(guid)));
        // SAFETY: a mapping as long as the page, zeroes at first, never
        // unmapped.
        unsafe {
            let size = size_of::<Page>();
            let mapping = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                size as u32,
                &name,
            )
            .unwrap();
            let view = MapViewOfFile(mapping, FILE_MAP_WRITE, 0, 0, size);
            let page = &*view.Value.cast::<Page>();
            page.begin();
            (page, mapping)
        }
    }

    #[test]
    fn the_effect_gets_the_settings_as_soon_as_it_is_there() {
        let guid = "{b1f3c6f0-5a0e-4d3b-9a44-8f1f3f6e2a11}";
        let (tell, told) = channel();
        let first = Profile::Streaming.settings();
        let desk = Desk::new(guid.to_owned(), &first, move || tell.send(()).unwrap()).unwrap();
        assert!(told.recv_timeout(Duration::from_millis(200)).is_err());
        assert!(desk.page(|_| ()).is_none());

        // A program listens: the effect makes its page and says so.
        let (page, _mapping) = effect_makes(guid);
        let seat = page.sit(1, 48_000, 1).unwrap();
        // SAFETY: the event is closed with the process.
        unsafe {
            let here = HSTRING::from(live::named(HERE));
            SetEvent(OpenEventW(EVENT_MODIFY_STATE, false, &here).unwrap()).unwrap();
        }
        told.recv_timeout(Duration::from_secs(5)).expect("told");
        assert_eq!(seat.settings.take(), Some(first.words()));

        let other = Profile::QuietRoom.settings();
        desk.send(&other);
        assert_eq!(seat.settings.take(), Some(other.words()));
        // Another program's effect, in another seat.
        let next = page.sit(1, 44_100, 2).unwrap();
        assert_eq!(next.settings.take(), Some(other.words()));

        // VANTA ends.
        drop(desk);
        let last = seat.settings.take().map(|w| Settings::from_words(&w));
        assert_eq!(last, Some(Settings::RAW));
    }
}
