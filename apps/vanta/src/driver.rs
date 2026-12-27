//! The PawnIO driver, which reads the processor's temperature and power
//! (General's "Optional components", `07` P8; `00` §0.6: off by default).
//!
//! VANTA carries PawnIO's own setup, unmodified, beside its program; the
//! elevated task runs it when the user turns the readings on and the driver
//! is not there ([`crate::elevated::Operation::InstallDriver`]). It is
//! PawnIO's, and stays when they are turned off: other programs may use it,
//! and Windows lists it among the installed apps.
//!
//! The service reads through it, not VANTA (`vanta_fps::processor`).

use std::path::PathBuf;

/// PawnIO's setup, beside VANTA's program.
const SETUP: &str = vanta_core::files::DRIVER;
/// The SHA-256 of the one this build carries (`xtask package` ships no
/// other).
const SETUP_SHA256: &str = "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032";

/// Whether the driver is on this computer.
pub fn installed() -> bool {
    std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .is_some_and(|dir| dir.join(r"PawnIO\PawnIOLib.dll").is_file())
}

/// The setup beside this program; in a development build, the
/// repository's.
fn setup() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.with_file_name(SETUP);
    if beside.is_file() || !cfg!(debug_assertions) {
        return Some(beside);
    }
    Some(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../build/pawnio")
            .join(SETUP),
    )
}

/// The elevated task's part: runs the setup beside this program
/// ([`install_from`]).
#[cfg(windows)]
pub fn install() -> bool {
    setup().is_some_and(|path| install_from(&path))
}

/// Runs the setup at `path`, when it is the one this build carries; whether
/// the driver is there after. The file cannot be changed between the check
/// and the run: it is held open, shared for reading only.
#[cfg(windows)]
pub fn install_from(path: &std::path::Path) -> bool {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::process::CommandExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path);
    let Ok(mut held) = held else {
        return false;
    };
    let mut bytes = Vec::new();
    if held.read_to_end(&mut bytes).is_err() || !is_ours(&bytes) {
        return false;
    }
    let ran = std::process::Command::new(path)
        .args(["-install", "-silent"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    // It takes seconds. One that waits for something nobody sees is left to
    // itself: what started it goes on.
    let until = std::time::Instant::now() + LONGEST;
    let ended = ran.is_ok_and(|mut setup| loop {
        match setup.try_wait() {
            Ok(None) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            ended => break matches!(ended, Ok(Some(_))),
        }
    });
    drop(held);
    ended && installed()
}

/// The longest its setup is waited for.
#[cfg(windows)]
const LONGEST: std::time::Duration = std::time::Duration::from_secs(180);

fn is_ours(bytes: &[u8]) -> bool {
    crate::elevated::hex(&crate::elevated::sha256(bytes)) == SETUP_SHA256
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_setup_this_build_carries_is_run() {
        let path = setup().unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        assert!(is_ours(&bytes), "{}", path.display());
        bytes[0] ^= 1;
        assert!(!is_ours(&bytes));
        assert!(!is_ours(b""));
    }
}
