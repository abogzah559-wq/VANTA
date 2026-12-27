//! The icon choices 0.1.0 kept (a backup still carries the pictures they
//! name), and the small COM helpers the apps' code shares.
#![allow(unsafe_code)] // Win32 COM below.

use crate::glyph_icon::Glyph;
use crate::icon_looks::Look;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// What one app wears.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub enum Choice {
    /// The look chosen for every app.
    #[default]
    Follow,
    /// Its own look.
    Look(Look),
    /// A picture the user chose (path of an `.ico` or a picture).
    Picture(String),
    /// A shape from the icon library, coloured.
    Glyph(Glyph),
}

/// The choices, kept in VANTA's data folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Saved {
    pub look: Look,
    /// The look follows Windows: the apps' own icons in light mode, Dark in
    /// dark mode (`look` is then not used).
    pub auto: bool,
    /// By the shortcut's path.
    pub apps: BTreeMap<String, Choice>,
    /// The apps pinned to the taskbar take the looks too.
    pub taskbar: bool,
    /// The Start menu's apps are listed and take the looks too.
    pub start: bool,
}

// ── Windows ──────────────────────────────────────────────────────────────

/// COM on this thread for the life of the value.
#[cfg(windows)]
pub(crate) struct Com(bool);

#[cfg(windows)]
impl Com {
    pub(crate) fn new() -> Com {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        // SAFETY: no reserved argument; balanced in Drop on this thread.
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

#[cfg(windows)]
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx in `new`.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(windows)]
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub(crate) fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    // SAFETY: `id` is a live GUID; the returned string is freed below.
    let p = unsafe { SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None) }.ok()?;
    // SAFETY: SHGetKnownFolderPath returned a NUL-terminated string.
    let s = unsafe { p.to_string() }.ok();
    // SAFETY: the string came from SHGetKnownFolderPath, freed once.
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s.map(PathBuf::from)
}
