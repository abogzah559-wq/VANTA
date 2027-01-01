//! Where what opens the user's Discord is kept: Windows' Credential
//! Manager, never a file of VANTA's and never the log.

#![allow(unsafe_code)]

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_MAX_CREDENTIAL_BLOB_SIZE,
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
};

/// What is kept, each under a name of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kept {
    /// The tokens of the sign-in.
    Tokens,
    /// The application's secret, when Discord asked for it.
    Secret,
}

/// A place secrets are kept in.
pub trait Vault: Send + Sync {
    fn read(&self, what: Kept) -> Option<String>;
    fn write(&self, what: Kept, text: &str) -> std::io::Result<()>;
    fn forget(&self, what: Kept);
}

/// Windows' Credential Manager.
pub struct Credentials;

impl Credentials {
    fn name(what: Kept) -> HSTRING {
        HSTRING::from(match what {
            Kept::Tokens => "VANTA/discord/tokens",
            Kept::Secret => "VANTA/discord/secret",
        })
    }
}

impl Vault for Credentials {
    fn read(&self, what: Kept) -> Option<String> {
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: Windows hands over one credential, read while it is ours
        // and given back.
        unsafe {
            CredReadW(&Self::name(what), CRED_TYPE_GENERIC, None, &mut found).ok()?;
            let c = found.as_ref()?;
            let bytes = if c.CredentialBlob.is_null() {
                &[][..]
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)
            };
            let text = String::from_utf8(bytes.to_vec()).ok();
            CredFree(found.cast());
            text
        }
    }

    fn write(&self, what: Kept, text: &str) -> std::io::Result<()> {
        if text.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        let name = Self::name(what);
        let mut user = HSTRING::from("Discord").to_vec();
        user.push(0);
        let mut blob = text.as_bytes().to_vec();
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_ptr().cast_mut()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR(user.as_mut_ptr()),
            ..Default::default()
        };
        // SAFETY: the texts and the blob outlive the call, which copies them.
        unsafe { CredWriteW(&credential, 0) }.map_err(std::io::Error::other)
    }

    fn forget(&self, what: Kept) {
        // SAFETY: a name of VANTA's own.
        if let Err(e) = unsafe { CredDeleteW(&Self::name(what), CRED_TYPE_GENERIC, None) } {
            if e.code() != ERROR_NOT_FOUND.to_hresult() {
                crate::log::error("discord", &e);
            }
        }
    }
}

/// A vault in memory, for tests.
#[derive(Default)]
pub struct InMemory(std::sync::Mutex<std::collections::HashMap<Kept, String>>);

impl Vault for InMemory {
    fn read(&self, what: Kept) -> Option<String> {
        self.0.lock().ok()?.get(&what).cloned()
    }

    fn write(&self, what: Kept, text: &str) -> std::io::Result<()> {
        if let Ok(mut all) = self.0.lock() {
            all.insert(what, text.to_owned());
        }
        Ok(())
    }

    fn forget(&self, what: Kept) {
        if let Ok(mut all) = self.0.lock() {
            all.remove(&what);
        }
    }
}
