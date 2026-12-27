//! Whether this copy runs as administrator. VANTA never stays so (`01` §4):
//! started that way it starts itself again without, and what needs the
//! rights goes through the elevated task (`elevated`). Where there is no
//! "without" (UAC off, Windows' own Administrator account) it carries on.

/// True when this copy runs as administrator (read once).
pub fn is_elevated() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        #[cfg(windows)]
        {
            win::is_elevated()
        }
        #[cfg(not(windows))]
        false
    })
}

/// True when this copy runs as administrator and the user's own rights are
/// less: started again through Explorer it would have those. With UAC off,
/// or on Windows' own Administrator account, every program has the full
/// rights, Explorer too, and there is nothing to go down to.
pub fn can_go_down() -> bool {
    #[cfg(windows)]
    {
        win::can_go_down()
    }
    #[cfg(not(windows))]
    false
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    /// Whether the token is the full one of a pair (`TokenElevationType`).
    pub fn can_go_down() -> bool {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevationType, TokenElevationTypeFull, TOKEN_ELEVATION_TYPE,
            TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        // SAFETY: as in `is_elevated` below.
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut kind = TOKEN_ELEVATION_TYPE::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevationType,
                Some(&mut kind as *mut _ as *mut _),
                std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as u32,
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && kind == TokenElevationTypeFull
        }
    }

    pub fn is_elevated() -> bool {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        // SAFETY: the token is opened for querying and closed; the struct is
        // sized for the class asked.
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut e = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut e as *mut _ as *mut _),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && e.TokenIsElevated != 0
        }
    }
}
