//! Per-user Windows autostart via the registry Run key.
//!
//! Uses the `winreg` crate for direct registry access — no subprocesses are
//! spawned so there is no risk of the operation hanging.
//!
//! Writes/removes `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run\TztRig`.
//!
//! Also manages `StartupApproved\Run\TztRig` so the toggle stays in sync
//! with the Windows "Apps > Startup" page, which marks disabled entries with
//! a REG_BINARY value whose first byte is odd ([`starts_it`]).
//!
//! 0.1.0's way: VANTA now starts through a task of the user's own
//! ([`crate::sign_in`]), which takes this value over.

use std::io;
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE},
    RegKey,
};

const RUN_PATH: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_PATH: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE_NAME: &str = "TztRig";

fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

/// Returns `true` if `exe` sits under a cargo `target/debug` or `target/release`
/// directory, i.e. it's a local build rather than an installed copy.
///
/// Guards against a dev build silently overwriting the real autostart entry:
/// the Settings dialog re-registers on every Save while the checkbox is
/// enabled, so running the app from `cargo build` and saving settings must
/// never point the real Run key at a `target\` exe.
pub(crate) fn is_cargo_build_artifact(exe: &std::path::Path) -> bool {
    let mut components = exe.components().peekable();
    while let Some(c) = components.next() {
        if c.as_os_str().eq_ignore_ascii_case("target") {
            if let Some(next) = components.peek() {
                let name = next.as_os_str();
                if name.eq_ignore_ascii_case("debug") || name.eq_ignore_ascii_case("release") {
                    return true;
                }
            }
        }
    }
    false
}

/// Removes the autostart registry value and any StartupApproved entry.
/// Succeeds silently if the values are already absent.
///
/// No-ops (returns `Ok`) when running from a local cargo build — see
/// [`is_cargo_build_artifact`].
pub fn unregister_autostart() -> Result<(), String> {
    if std::env::current_exe().is_ok_and(|e| is_cargo_build_artifact(&e)) {
        return Ok(());
    }

    let run = hkcu()
        .open_subkey_with_flags(RUN_PATH, KEY_WRITE)
        .map_err(|e| format!("Cannot open Run key for writing: {e}"))?;

    match run.delete_value(VALUE_NAME) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Cannot delete Run value: {e}")),
    }

    // Clean up StartupApproved (best-effort).
    if let Ok(approved) = hkcu().open_subkey_with_flags(APPROVED_PATH, KEY_WRITE) {
        let _ = approved.delete_value(VALUE_NAME);
    }

    Ok(())
}

/// Returns `true` if the Run key value exists, regardless of StartupApproved.
/// Used at startup to decide whether to re-register a missing entry, without
/// overriding a Windows Settings > Startup disable.
pub fn is_run_key_present() -> bool {
    hkcu()
        .open_subkey_with_flags(RUN_PATH, KEY_READ)
        .ok()
        .and_then(|key| key.get_value::<String, _>(VALUE_NAME).ok())
        .is_some()
}

/// Whether a `StartupApproved` value lets its program start: Windows reads
/// an even first byte as on, an odd one as off (0x02 and 0x06 on, 0x03 and
/// 0x07 off), and an empty value as none.
fn starts_it(value: &[u8]) -> bool {
    value.first().is_none_or(|first| first % 2 == 0)
}

/// The Run value, when it is there: whether Windows starts VANTA with it.
pub fn run_value() -> Option<bool> {
    is_run_key_present().then(|| is_autostart_registered_with_log(|_| {}))
}

/// Returns `true` only if the autostart entry exists **and** has not been
/// disabled via the Windows "Apps > Startup" page or Task Manager
/// ([`starts_it`]; absent = enabled).
///
/// The `debug_log` callback receives diagnostic lines so callers can write
/// them to the application log without this module depending on AppHandle.
pub fn is_autostart_registered_with_log(mut debug_log: impl FnMut(&str)) -> bool {
    let hkcu = hkcu();

    // 1. The Run value must exist.
    let run_present = hkcu
        .open_subkey_with_flags(RUN_PATH, KEY_READ)
        .ok()
        .and_then(|key| key.get_value::<String, _>(VALUE_NAME).ok())
        .is_some();

    debug_log(&format!("autostart: Run key present = {run_present}"));
    if !run_present {
        return false;
    }

    // 2. Check StartupApproved: Windows may have disabled it.
    match hkcu.open_subkey_with_flags(APPROVED_PATH, KEY_READ) {
        Err(_) => debug_log("autostart: StartupApproved key absent (= enabled)"),
        Ok(approved) => match approved.get_raw_value(VALUE_NAME) {
            Err(_) => debug_log("autostart: StartupApproved entry absent (= enabled)"),
            Ok(raw) => {
                debug_log(&format!(
                    "autostart: StartupApproved first byte = {:02x?}",
                    raw.bytes.first()
                ));
                if !starts_it(&raw.bytes) {
                    debug_log("autostart: disabled via Windows Settings");
                    return false;
                }
            }
        },
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn detects_debug_and_release_build_artifacts() {
        assert!(is_cargo_build_artifact(&PathBuf::from(
            r"C:\repo\target\debug\vanta.exe"
        )));
        assert!(is_cargo_build_artifact(&PathBuf::from(
            r"C:\repo\target\release\vanta.exe"
        )));
    }

    #[test]
    fn an_even_first_byte_starts_it_and_an_odd_one_does_not() {
        for on in [0x00, 0x02, 0x06] {
            assert!(starts_it(&[on, 0, 0, 0]), "{on:#04x}");
        }
        for off in [0x01, 0x03, 0x07] {
            assert!(!starts_it(&[off, 0, 0, 0]), "{off:#04x}");
        }
        assert!(starts_it(&[]));
    }

    #[test]
    fn does_not_flag_installed_exe() {
        assert!(!is_cargo_build_artifact(&PathBuf::from(
            r"C:\Program Files\VANTA\vanta.exe"
        )));
    }
}
