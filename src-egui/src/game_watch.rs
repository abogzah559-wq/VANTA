//! Watches for the games that have a profile: when one starts, its overlay,
//! recording and screen filter take over, and when it closes what was there
//! comes back (`tzt_core::game_profiles`).

use crate::lock_ext::LockSafe;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tzt_core::settings::{self, Settings};

/// How often the running programs are looked at.
const EVERY: Duration = Duration::from_secs(3);

/// The file names of every running program, lower case.
fn running() -> HashSet<String> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    sys.processes()
        .values()
        .map(|p| p.name().to_string_lossy().to_lowercase())
        .collect()
}

/// The programs with a window of their own, for the "add a game" list:
/// file name (lower case), sorted, VANTA and Windows' own left out.
pub fn candidates() -> Vec<String> {
    const NOT_GAMES: &[&str] = &[
        "vanta.exe",
        "explorer.exe",
        "applicationframehost.exe",
        "systemsettings.exe",
        "textinputhost.exe",
        "shellexperiencehost.exe",
        "searchhost.exe",
        "startmenuexperiencehost.exe",
        "lockapp.exe",
        "dwm.exe",
    ];
    let mut names: Vec<String> = crate::taskbar_extras::window_programs()
        .into_iter()
        .map(|p| tzt_core::game_profiles::exe_name(&p))
        .filter(|n| n.ends_with(".exe") && !NOT_GAMES.contains(&n.as_str()))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Starts the watch. It does nothing while no game has a profile.
pub fn start(settings: Arc<Mutex<Settings>>, reload: Arc<AtomicBool>, dir: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("game-profiles".into())
        .spawn(move || loop {
            let idle = {
                let s = settings.lock_safe();
                s.game_profiles.is_empty() && s.game_profile_before.is_none()
            };
            if !idle {
                // Read without the settings held: it takes a moment.
                let now = running();
                let mut s = settings.lock_safe();
                if tzt_core::game_profiles::step(&mut s, &|exe| now.contains(exe)) {
                    let on = s.game_profile_before.as_ref().map(|b| b.exe.clone());
                    if let Err(e) = settings::persist_settings(&dir, &s) {
                        tzt_core::debug::log_error(&dir, &format!("game profile: not saved: {e}"));
                    }
                    drop(s);
                    reload.store(true, Ordering::Relaxed);
                    tzt_core::debug::log_debug(
                        &dir,
                        &match on {
                            Some(exe) => format!("game profile: on for {exe}"),
                            None => "game profile: off, settings as before".to_owned(),
                        },
                    );
                }
            }
            std::thread::sleep(EVERY);
        });
}
