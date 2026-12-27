//! How long the user has been away from the keyboard and the mouse.

#![allow(unsafe_code)]

/// How long since the keyboard or mouse was last used, in milliseconds
/// (Windows keeps this: nothing is hooked or watched for it).
pub fn input_idle_ms() -> u32 {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: a structure of the stated size; no arguments for the tick.
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() {
            return 0;
        }
        GetTickCount().wrapping_sub(info.dwTime)
    }
}
