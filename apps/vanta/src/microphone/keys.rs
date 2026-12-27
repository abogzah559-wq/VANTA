//! The registry keys of the effect, in the elevated task (`06` M1): a
//! microphone without effects has no key for them, and an administrator may
//! write values there but make and delete no key. The right to restore
//! backups allows both, without changing who may do what. Keys left with
//! nothing in them go again: the registry is then as it was.
#![allow(unsafe_code)]

use vanta_core::ledger::{Hive, Target};
use windows::core::HSTRING;
use windows::Wdk::System::Registry::NtDeleteKey;
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryInfoKeyW, HKEY, HKEY_LOCAL_MACHINE,
    KEY_READ, KEY_WRITE, REG_OPTION_BACKUP_RESTORE,
};

use super::places;

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: a key this module opened, closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Opens `path`, with the rights of a restore; makes it when there is none
/// and `make` is asked.
fn open(path: &str, make: bool) -> Option<Key> {
    let name = HSTRING::from(path);
    let mut key = HKEY::default();
    // SAFETY: the name lives for the call; the key is closed by `Key`.
    let r = unsafe {
        if make {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                &name,
                None,
                None,
                REG_OPTION_BACKUP_RESTORE,
                KEY_READ | KEY_WRITE,
                None,
                &mut key,
                None,
            )
        } else {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                &name,
                Some(REG_OPTION_BACKUP_RESTORE.0),
                KEY_READ | KEY_WRITE,
                &mut key,
            )
        }
    };
    (r == ERROR_SUCCESS).then_some(Key(key))
}

/// The keys `targets` are in, each once.
fn keys<'a>(targets: impl Iterator<Item = &'a Target>) -> Vec<&'a str> {
    let mut out: Vec<&str> = targets
        .filter(|t| places::is_place(t))
        .filter_map(|t| match t {
            Target::Registry {
                hive: Hive::Machine,
                key,
                ..
            } => Some(key.as_str()),
            _ => None,
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Makes the key of a microphone's effects where there is none.
pub fn make<'a>(targets: impl Iterator<Item = &'a Target>) {
    let targets: Vec<&Target> = targets
        .filter(|t| places::microphone_of(t).is_some())
        .collect();
    for key in keys(targets.into_iter()) {
        if open(key, false).is_none() {
            let _ = open(key, true);
        }
    }
}

/// Deletes the keys `targets` are in that hold nothing any more, and the
/// effect's own class key above them.
pub fn tidy<'a>(targets: impl Iterator<Item = &'a Target>) {
    // The longest first: a key goes only once the ones in it are gone.
    let mut all = keys(targets);
    all.sort_unstable_by_key(|k| std::cmp::Reverse(k.len()));
    for path in all {
        let Some(key) = open(path, false) else {
            continue;
        };
        let (mut inside, mut values) = (1u32, 1u32);
        // SAFETY: an open key; Windows writes the two counts.
        unsafe {
            let read = RegQueryInfoKeyW(
                key.0,
                None,
                None,
                None,
                Some(&mut inside),
                None,
                None,
                Some(&mut values),
                None,
                None,
                None,
                None,
            );
            if read == ERROR_SUCCESS && inside == 0 && values == 0 {
                let _ = NtDeleteKey(HANDLE(key.0 .0));
            }
        }
    }
}
