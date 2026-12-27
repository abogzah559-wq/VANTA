//! Whether the tests run on a Windows Server, as GitHub's machines do.

use windows::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOEXW};

/// A server has no window capture, no player of videos and no decoder of
/// WebP. VANTA is not for one; what does not need them is tested there too.
pub fn server() -> bool {
    /// `VER_NT_WORKSTATION`: Windows 10 or 11.
    const WORKSTATION: u8 = 1;
    let mut v = OSVERSIONINFOEXW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOEXW>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure is as long as it says it is.
    let read = unsafe { GetVersionExW(std::ptr::from_mut(&mut v).cast()) };
    read.is_ok() && v.wProductType != WORKSTATION
}
