#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! `VANTA-Setup.exe`, and `uninstall.exe` in VANTA's folder: the same
//! program, without the files it carries (`vanta_setup`).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

fn main() {
    #[cfg(windows)]
    {
        vanta_setup::only_windows_libraries();
        let program = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let args: Vec<String> = std::env::args().skip(1).collect();
        vanta::i18n::set_language("auto");
        std::process::exit(vanta_setup::run(&program, &args));
    }
}
