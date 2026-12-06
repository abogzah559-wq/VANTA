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

/// News often comes in a burst (a game taking the screen, a page saving
/// twice): this long is waited so that one look answers all of it.
const SETTLE: Duration = Duration::from_millis(400);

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
    games_among(crate::taskbar_extras::window_programs())
}

/// Of the programs' paths: the file names that can be a game, lower case,
/// sorted, each once.
fn games_among(programs: impl IntoIterator<Item = String>) -> Vec<String> {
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
    let mut names: Vec<String> = programs
        .into_iter()
        .map(|p| tzt_core::game_profiles::exe_name(&p))
        .filter(|n| n.ends_with(".exe") && !NOT_GAMES.contains(&n.as_str()))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Starts the watch. It sleeps until a game with a profile comes to the
/// front, one that was seen ends, or the settings change (a profile added
/// or taken away); only then are the running programs looked at.
pub fn start(settings: Arc<Mutex<Settings>>, reload: Arc<AtomicBool>, dir: PathBuf) {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    {
        let tx = tx.clone();
        settings::on_change(move || {
            let _ = tx.send(());
        });
    }
    crate::hub::on_front(move |front| {
        if front.game {
            let _ = tx.send(());
            // Its end is news too: what was there comes back then.
            let tx = tx.clone();
            crate::hub::when_gone(front.pid, move || {
                let _ = tx.send(());
            });
        }
    });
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
            if rx.recv().is_err() {
                return;
            }
            // Several pieces of news at once are one look.
            std::thread::sleep(SETTLE);
            while rx.try_recv().is_ok() {}
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_to_add_a_game_from_has_each_program_once_without_windows_own_or_vanta() {
        let games = games_among(
            [
                r"C:\Games\Hades\Hades.exe",
                r"C:\Windows\explorer.exe",
                r"C:\Program Files\VANTA\vanta.exe",
                r"D:\Steam\steamapps\common\Hades\HADES.EXE",
                r"C:\Windows\SystemApps\X\StartMenuExperienceHost.exe",
                r"C:\Games\Celeste\Celeste.exe",
                r"C:\Tools\script.cmd",
            ]
            .map(str::to_owned),
        );
        assert_eq!(games, ["celeste.exe", "hades.exe"]);
    }

    #[test]
    fn no_programs_no_games() {
        assert!(games_among(Vec::new()).is_empty());
    }
}
