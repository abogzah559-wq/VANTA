//! Starts VANTA as the person at the desktop, not as the administrator who
//! may have approved the install.
//!
//! `#![allow(unsafe_code)]`: another process's rights have no safe wrapper.
#![allow(unsafe_code)]

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::process::Command;

use windows::core::{w, Result, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, ERROR_NOT_FOUND, HANDLE};
use windows::Win32::Security::{
    DuplicateTokenEx, SecurityImpersonation, TokenPrimary, TOKEN_ADJUST_DEFAULT,
    TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY,
};
use windows::Win32::System::Threading::{
    CreateMutexW, CreateProcessWithTokenW, OpenProcess, OpenProcessToken, LOGON_WITH_PROFILE,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetShellWindow, GetWindowThreadProcessId, SetForegroundWindow,
};

/// The installer's window is one at a time, an installer's or an
/// uninstaller's: held while it is open.
const ONE: PCWSTR = w!(r"Local\VANTA-Setup");

/// This program is the only one with a window, while what it gives is
/// kept; `None` when another is open.
pub fn alone() -> Option<OwnedHandle> {
    // SAFETY: a static name; the handle has one owner. The thread's last
    // error is read before anything else can change it.
    unsafe {
        let mutex = CreateMutexW(None, false, ONE).ok()?;
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        let mutex = OwnedHandle::from_raw_handle(mutex.0);
        (!taken).then_some(mutex)
    }
}

/// Brings the window that has one of `titles` to the front.
pub fn to_the_front(titles: &[&str]) {
    for title in titles {
        // SAFETY: the title is NUL-terminated and outlives the call; a
        // window that is gone meanwhile is an error, not a crash.
        unsafe {
            if let Ok(window) = FindWindowW(None, &HSTRING::from(*title)) {
                let _ = SetForegroundWindow(window);
                return;
            }
        }
    }
}

/// Starts `app` with `args`; whether it started. With administrator rights
/// it takes the desktop's own instead.
pub fn start(app: &Path, args: &[&str]) -> bool {
    if vanta::elevation::is_elevated() {
        match as_the_desktop(app, args) {
            Ok(()) => return true,
            Err(e) => crate::note("starting VANTA as the person", &e),
        }
    }
    let mut program = Command::new(app);
    program.args(args);
    if let Some(dir) = app.parent() {
        program.current_dir(dir);
    }
    program.spawn().is_ok()
}

fn as_the_desktop(app: &Path, args: &[&str]) -> Result<()> {
    let owned = |h: HANDLE| {
        // SAFETY: a handle Windows just gave, with one owner.
        unsafe { OwnedHandle::from_raw_handle(h.0) }
    };
    let raw = |h: &OwnedHandle| HANDLE(h.as_raw_handle());
    let line = std::iter::once(format!("\"{}\"", app.display()))
        .chain(args.iter().map(|a| (*a).to_owned()))
        .collect::<Vec<_>>()
        .join(" ");
    let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
    let dir = HSTRING::from(app.parent().unwrap_or(app).as_os_str());
    // SAFETY: every handle has an owner that closes it; the texts are
    // NUL-terminated and outlive the calls; the structures are zeroed and
    // sized as Windows asks.
    unsafe {
        let shell = GetShellWindow();
        if shell.is_invalid() {
            return Err(ERROR_NOT_FOUND.into());
        }
        let mut id = 0u32;
        GetWindowThreadProcessId(shell, Some(&mut id));
        let process = owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id)?);
        let mut token = HANDLE::default();
        OpenProcessToken(raw(&process), TOKEN_DUPLICATE, &mut token)?;
        let token = owned(token);
        let mut own = HANDLE::default();
        DuplicateTokenEx(
            raw(&token),
            TOKEN_QUERY
                | TOKEN_ASSIGN_PRIMARY
                | TOKEN_DUPLICATE
                | TOKEN_ADJUST_DEFAULT
                | TOKEN_ADJUST_SESSIONID,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut own,
        )?;
        let own = owned(own);
        let startup = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut made = PROCESS_INFORMATION::default();
        CreateProcessWithTokenW(
            raw(&own),
            LOGON_WITH_PROFILE,
            &HSTRING::from(app.as_os_str()),
            Some(PWSTR(line.as_mut_ptr())),
            PROCESS_CREATION_FLAGS(0),
            None,
            &dir,
            &startup,
            &mut made,
        )?;
        drop((owned(made.hProcess), owned(made.hThread)));
    }
    Ok(())
}
