//! VANTA's folder outside Program Files: only administrators may change
//! what is in it. The frame rate service and the microphone's effect run
//! from there with Windows' own rights, so a folder anybody can write to
//! would give those rights away.
//!
//! `#![allow(unsafe_code)]`: a folder's security has no safe wrapper.
#![allow(unsafe_code)]

use std::path::Path;

use windows::core::{BOOL, HSTRING};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
    SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, IsWellKnownSid,
    WinBuiltinAdministratorsSid, WinLocalSystemSid, ACL, DACL_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::CreateDirectoryW;

/// As Program Files is: the administrators' and Windows' own, for everyone
/// else to read and run, apps from the Store too; nothing taken from the
/// folder above.
const ADMINISTRATORS: &str =
    "O:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;OICI;0x1200a9;;;AC)";

struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: Windows made it with LocalAlloc; freed once.
        unsafe { LocalFree(Some(HLOCAL(self.0 .0))) };
    }
}

fn administrators() -> windows::core::Result<Descriptor> {
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: a NUL-terminated string and an out-parameter.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &HSTRING::from(ADMINISTRATORS),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )?;
    }
    Ok(Descriptor(sd))
}

/// Whether `dir` is in Program Files, whose rights are right as they are.
pub fn in_program_files(dir: &Path) -> bool {
    std::env::var_os("ProgramFiles").is_some_and(|p| {
        let (dir, p) = (
            dir.to_string_lossy().to_ascii_lowercase(),
            p.to_string_lossy().to_ascii_lowercase(),
        );
        dir.starts_with(&format!(r"{p}\"))
    })
}

/// Whether `dir` is the administrators' or Windows' own: an ordinary user
/// cannot have made it.
pub fn is_administrators(dir: &Path) -> bool {
    let (mut owner, mut sd) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    // SAFETY: a NUL-terminated path and out-parameters; the owner points into
    // the descriptor, which is freed after it was looked at.
    unsafe {
        let read = GetNamedSecurityInfoW(
            &HSTRING::from(dir.as_os_str()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            &mut sd,
        );
        let descriptor = Descriptor(sd);
        let ours = read.is_ok()
            && [WinBuiltinAdministratorsSid, WinLocalSystemSid]
                .into_iter()
                .any(|kind| IsWellKnownSid(owner, kind).as_bool());
        drop(descriptor);
        ours
    }
}

/// Makes the folder `dir` the administrators' from its first moment, or
/// makes it theirs when it is there.
pub fn make(dir: &Path) -> Result<(), String> {
    let said = |e: windows::core::Error| format!("{}: {}", dir.display(), e.message());
    let descriptor = administrators().map_err(said)?;
    let path = HSTRING::from(dir.as_os_str());
    // An empty one is made anew: who made it may still hold it open with
    // rights that new ones do not take away.
    if std::fs::remove_dir(dir).is_ok() || !dir.exists() {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0 .0,
            bInheritHandle: BOOL(0),
        };
        // SAFETY: a NUL-terminated path and attributes that outlive the
        // call.
        return unsafe { CreateDirectoryW(&path, Some(&attributes)) }.map_err(said);
    }
    let (mut owner, mut defaulted) = (PSID::default(), BOOL(0));
    let (mut acl, mut present) = (std::ptr::null_mut::<ACL>(), BOOL(0));
    // SAFETY: a live descriptor; what comes out points into it and is used
    // while it lives.
    unsafe {
        GetSecurityDescriptorOwner(descriptor.0, &mut owner, &mut defaulted).map_err(said)?;
        GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut acl, &mut defaulted)
            .map_err(said)?;
        SetNamedSecurityInfoW(
            &path,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            Some(owner),
            None,
            Some(acl),
            None,
        )
        .ok()
        .map_err(said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_files_is_known() {
        let files = std::env::var("ProgramFiles").unwrap();
        assert!(in_program_files(&Path::new(&files).join("VANTA")));
        assert!(!in_program_files(Path::new(&format!("{files} old\\VANTA"))));
        assert!(!in_program_files(Path::new(r"D:\VANTA")));
    }

    #[test]
    fn the_rights_are_ones_windows_knows() {
        assert!(administrators().is_ok());
    }
}
