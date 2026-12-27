//! Windows' do not disturb (`04` S4's quick action): read and set through
//! Windows' quiet-hours settings (`CLSID_QuietHoursSettings`, served by
//! Windows itself), the setting the notification centre's "Do not disturb"
//! changes. On is the profile Windows' own do not disturb picks ("Priority
//! only": the user's priority notifications still come); off,
//! "Unrestricted".
//!
//! The interface is undocumented (`01` §5): [`is_on`] is the probe, and
//! what offers the setting hides when it reads nothing. Windows' focus
//! sessions (`Windows.UI.Shell.FocusSessionManager`), the documented way,
//! are a limited access feature Windows refuses to apps without
//! Microsoft's key, and its quiet-hours notification state only reports a
//! change (`_dev/decisions.md`, 2026-12-15 S4).
#![allow(unsafe_code)]

use std::ffi::c_void;

use vanta_core::aside::aside;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_LOCAL_SERVER};
use windows_core::{interface, IUnknown, IUnknown_Vtbl, GUID, HRESULT, PCWSTR, PWSTR};

/// Windows' quiet-hours settings.
const SETTINGS: GUID = GUID::from_u128(0xf533_21fa_34f8_4b7f_b9a3_3618_77cb_94cf);

/// The profile that lets everything through.
const OFF: &str = "Microsoft.QuietHoursProfile.Unrestricted";
/// Windows' do not disturb.
const ON: &str = "Microsoft.QuietHoursProfile.PriorityOnly";

/// Its first two methods (`get_UserSelectedProfile`, `put_UserSelectedProfile`);
/// the rest are not called.
#[interface("6bff4732-81ec-4ffb-ae67-b6c1bc29631f")]
unsafe trait IQuietHoursSettings: IUnknown {
    fn user_selected_profile(&self, id: *mut PWSTR) -> HRESULT;
    fn set_user_selected_profile(&self, id: PCWSTR) -> HRESULT;
}

fn settings() -> windows_core::Result<IQuietHoursSettings> {
    // SAFETY: a plain activation of Windows' object, in its own process;
    // the thread has entered COM (`aside`).
    unsafe { CoCreateInstance(&SETTINGS, None, CLSCTX_LOCAL_SERVER) }
}

/// The profile chosen now.
fn profile(s: &IQuietHoursSettings) -> windows_core::Result<String> {
    let mut id = PWSTR::null();
    // SAFETY: `id` takes a string the call allocates; it is freed below.
    unsafe {
        s.user_selected_profile(&mut id).ok()?;
        let text = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0 as *const c_void));
        Ok(text)
    }
}

/// Whether a profile keeps notifications back.
pub fn quiet(profile: &str) -> bool {
    !profile.is_empty() && profile != OFF
}

/// Whether Windows' do not disturb is on; none when it cannot be read.
pub fn is_on() -> Option<bool> {
    aside(|| settings().and_then(|s| profile(&s)))
        .ok()
        .map(|p| quiet(&p))
}

/// Turns Windows' do not disturb on or off.
pub fn set(on: bool) -> windows_core::Result<()> {
    let id: Vec<u16> = if on { ON } else { OFF }
        .encode_utf16()
        .chain([0])
        .collect();
    aside(|| {
        let s = settings()?;
        // SAFETY: `id` is a terminated string that outlives the call.
        unsafe { s.set_user_selected_profile(PCWSTR(id.as_ptr())).ok() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_unrestricted_profile_is_off() {
        assert!(!quiet(OFF));
        assert!(quiet(ON));
        assert!(quiet("Microsoft.QuietHoursProfile.AlarmsOnly"));
        assert!(!quiet(""));
    }

    /// Read only: Windows answers on this computer (it sets nothing). By
    /// hand: a server's Windows (CI) may have no quiet hours.
    #[test]
    #[ignore = "reads Windows' quiet hours on this computer; run by hand"]
    fn windows_tells_whether_it_is_on() {
        assert!(
            is_on().is_some(),
            "Windows' quiet-hours settings did not answer"
        );
    }
}
