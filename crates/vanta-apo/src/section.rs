//! The page the effect shares with the app ([`vanta_audio::link::Page`]).

use std::mem::size_of;

use vanta_audio::link::{self, Page};
use windows::core::{w, Error, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, VirtualLock, FILE_MAP_READ, FILE_MAP_WRITE,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};

/// Who may open the page: Windows itself, the services' account the audio
/// engine runs as, and the people signed in to this computer (read and
/// write). The label lets the app, which has no administrator's rights,
/// write to what a service made.
const WHO: PCWSTR = w!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;LS)(A;;GRGW;;;IU)S:(ML;;NW;;;ME)");

/// The page, mapped for as long as this lives.
pub struct Section {
    mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: the page is atomics; the handle and the address are this
// process', not a thread's.
unsafe impl Send for Section {}
// SAFETY: as above.
unsafe impl Sync for Section {}

impl Section {
    /// The page for the microphone `guid`, made when there is none yet.
    pub fn open(guid: &str) -> Result<Section> {
        // A test has no right to make what every session sees.
        let everywhere = if cfg!(test) { "Local" } else { "Global" };
        let name = HSTRING::from(link::name(guid).replace("Global", everywhere));
        let mut who = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the descriptor is freed once, after the only call that
        // takes it.
        let mapping = unsafe {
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
            let mapping = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(&attributes),
                PAGE_READWRITE,
                0,
                size_of::<Page>() as u32,
                &name,
            );
            windows::Win32::Foundation::LocalFree(Some(HLOCAL(who.0)));
            mapping?
        };
        // SAFETY: the mapping is as long as the page (a shorter one of that
        // name makes the call fail).
        let view = unsafe {
            MapViewOfFile(
                mapping,
                FILE_MAP_READ | FILE_MAP_WRITE,
                0,
                0,
                size_of::<Page>(),
            )
        };
        if view.Value.is_null() {
            let e = Error::from_thread();
            // SAFETY: made above, closed once.
            let _ = unsafe { CloseHandle(mapping) };
            return Err(e);
        }
        let section = Section { mapping, view };
        section.page().begin();
        // The audio engine's own thread must not wait for the disk to bring
        // the page back. Refused, it is only slower.
        // SAFETY: the view, whole.
        let _ = unsafe { VirtualLock(view.Value, size_of::<Page>()) };
        Ok(section)
    }

    pub fn page(&self) -> &Page {
        // SAFETY: mapped as long as `self`, aligned (views begin at 64 KB),
        // long enough, and made of numbers any bytes are good for.
        unsafe { &*self.view.Value.cast::<Page>() }
    }
}

impl Drop for Section {
    fn drop(&mut self) {
        // SAFETY: both made by `open`, given back once.
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.mapping);
        }
    }
}
