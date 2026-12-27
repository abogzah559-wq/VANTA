//! VANTA's shell engine for Windows 11.
//!
//! Windows 11 draws its taskbar with XAML inside Explorer, so no setting
//! from outside reaches how it looks. Windows' own XAML diagnostics (the
//! interface developer tools use) can: VANTA asks Windows to load this
//! library into Explorer as a diagnostics tool. The engine then watches
//! the taskbar's XAML tree and gives its elements the property values
//! VANTA's rules ask for — and clears them again when a rule goes.
//!
//! The parts:
//! * [`host`]: the side VANTA runs — loads the engine into Explorer and
//!   tells it when the rules or the look changed;
//! * `entry`: what Windows calls — the hook that starts diagnostics on the
//!   taskbar's thread, and the COM tool that receives each XAML thread;
//! * `xaml`: the diagnostics interface itself (xamlOM.h);
//! * `tree`: the tree as Windows reports it, and the styling of elements;
//! * `rules`: the rules' text and how it is read;
//! * `values`: reading properties and making the values rules set;
//! * `effect`: the window effect behind the taskbar (clear, acrylic);
//! * `util`: the log, the tree dump and VANTA's registry values.
//!
//! Safe by design: it only sets and clears properties the rules name;
//! every call that fails is skipped and logged; nothing panics across the
//! boundary. VANTA loads it only on Windows builds it was tried on, and
//! stops loading it when Explorer keeps closing with it.
//!
//! What VANTA hands over, under `HKCU\Software\VANTA\Shell`: `Rules` (one
//! rule per line) and `TaskbarStyle` (the window effect). The event
//! `Local\VantaShellStyle` asks for both to be read again. The log is
//! `%TEMP%\vanta-shell.log`; while `%TEMP%\vanta-tree.on` exists the tree
//! is written to `%TEMP%\vanta-tree.log`.

#![allow(unsafe_code, non_snake_case, linker_messages)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

/// The diagnostics tool's class id (ours).
pub const CLSID_TAP: u128 = 0x5b2a_6c1e_9d0f_4b7a_8f3e_2c4d_6e8a_1b90;

/// The event that makes a loaded engine read the look again.
pub const STYLE_EVENT: &str = "Local\\VantaShellStyle";

/// The message that makes the hooked taskbar thread start the engine.
pub const LOAD_MESSAGE: &str = "VantaShellLoad";

/// Exists once the engine has found the taskbar's background.
pub const FOUND_EVENT: &str = "Local\\VantaShellFound";

/// Where the look is kept.
pub const KEY: &str = r"Software\VANTA\Shell";

/// The only programs the engine is ever loaded into: Windows' own shell
/// (the taskbar and folder windows, Start, the quick-settings panel, the
/// Settings app).
pub const SHELL_PROGRAMS: [&str; 5] = [
    "explorer.exe",
    "startmenuexperiencehost.exe",
    "shellhost.exe",
    "shellexperiencehost.exe",
    "systemsettings.exe",
];

/// Whether the program at `path` is one of [`SHELL_PROGRAMS`], running
/// from Windows' own folder (`windows`, as `%SystemRoot%` gives it). A
/// game, or a program that merely has one of those names somewhere else,
/// is not.
pub fn is_shell_program(path: &str, windows: &str) -> bool {
    let path = path.replace('/', "\\").to_lowercase();
    let windows = windows.trim_end_matches('\\').to_lowercase();
    let Some(name) = path.rsplit('\\').next() else {
        return false;
    };
    SHELL_PROGRAMS.contains(&name)
        && !windows.is_empty()
        && path.starts_with(&format!("{windows}\\"))
}

#[cfg(windows)]
mod effect;
#[cfg(windows)]
mod entry;
#[cfg(windows)]
pub mod host;
mod hover;
#[cfg(windows)]
mod rules;
#[cfg(windows)]
mod tree;
#[cfg(windows)]
mod util;
#[cfg(windows)]
mod values;
#[cfg(windows)]
mod wake;
#[cfg(windows)]
mod xaml;

#[cfg(test)]
mod shell_only_tests {
    use super::is_shell_program;

    #[test]
    fn the_engine_goes_only_into_windows_own_shell() {
        let win = r"C:\Windows";
        assert!(is_shell_program(r"C:\Windows\explorer.exe", win));
        assert!(is_shell_program(
            r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe",
            win
        ));
        assert!(is_shell_program(r"C:\WINDOWS\System32\ShellHost.exe", win));
        assert!(is_shell_program(
            r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe",
            win
        ));
    }

    #[test]
    fn never_into_a_game_or_any_other_program() {
        let win = r"C:\Windows";
        assert!(!is_shell_program(r"D:\Games\Elden Ring\eldenring.exe", win));
        assert!(!is_shell_program(
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            win
        ));
        assert!(!is_shell_program(r"C:\Windows\System32\notepad.exe", win));
        // The right name from the wrong place is not Windows' shell.
        assert!(!is_shell_program(r"D:\Games\explorer.exe", win));
        assert!(!is_shell_program(r"C:\WindowsOld\explorer.exe", win));
        assert!(!is_shell_program("explorer.exe", win));
        assert!(!is_shell_program(r"C:\Windows\explorer.exe", ""));
    }
}
