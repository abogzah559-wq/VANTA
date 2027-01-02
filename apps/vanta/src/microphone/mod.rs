//! The microphone's effect, turned on and off (`06` M1).
//!
//! VANTA's library (`vanta_apo.dll`, `crates/vanta-apo`) becomes the last
//! effect of the chosen microphone in Windows' audio engine ([`places`]):
//! every program then gets the sound it made, with no device to choose. On
//! is one elevated task ([`crate::elevated`]): it writes through the ledger,
//! starts Windows' audio again ([`service`]), and listens for a moment to
//! see the effect at work ([`live`]); when it is not, it puts everything
//! back and says why. Off puts back what was there before.
//!
//! Nothing here runs by itself: whoever shows the microphone's state asks.

pub mod desk;
pub mod ear;
pub mod hear;
mod keys;
pub mod live;
pub mod places;
mod service;
pub mod simple;
pub mod sound;
pub mod take;
pub mod watch;

use std::path::{Path, PathBuf};
use std::time::Duration;

use vanta_core::ledger::windows::Windows;
use vanta_core::ledger::{Change, Edit, Entry, Ledger, System, Value};

use crate::elevated::{AppSystem, Exit};

/// The ledger's source of everything written for it.
pub const SOURCE: &str = "microphone";

/// How long the effect may take to be at work once Windows' audio has
/// started again (`06` M1).
pub const PROOF: Duration = Duration::from_secs(5);

/// The library beside VANTA's program `exe`.
pub fn library_beside(exe: &Path) -> PathBuf {
    exe.with_file_name(places::LIBRARY)
}

/// Makes the effect the microphone `guid`'s, and of no other one. One
/// administrator prompt. An error says why nothing changed
/// ([`crate::elevated::DECLINED`] and the ones after it, or Windows' own
/// words). Blocks for some seconds: call it off the UI thread.
pub fn turn_on(exe: &Path, dir: &Path, guid: &str) -> Result<(), String> {
    // Held over the prompt and the listening: what another feature noted
    // meanwhile would be written away.
    let _only = vanta_core::ledger::lock();
    let mut sys = AppSystem::new(exe, dir).proving(guid);
    let mut ledger = Ledger::open(dir, &sys)?;
    let changes = wanted(&mut ledger, &sys, exe, guid)?;
    let edit = Edit::Apply {
        source: SOURCE.to_owned(),
        changes,
    };
    failed(ledger.edit(&mut sys, &[edit]))
}

/// The effect gone, and everything as it was before it. One administrator
/// prompt. Blocks: call it off the UI thread.
pub fn turn_off(exe: &Path, dir: &Path) -> Result<(), String> {
    let _only = vanta_core::ledger::lock();
    let mut sys = AppSystem::new(exe, dir);
    let mut ledger = Ledger::open(dir, &sys)?;
    leave_others(&mut ledger, &sys);
    let edit = Edit::Undo {
        source: SOURCE.to_owned(),
    };
    failed(ledger.edit(&mut sys, &[edit]))
}

/// The elevated task's part: makes `changes`, starts Windows' audio again
/// and, when `prove` names a microphone, listens to it until the effect
/// handles its sound. When a write fails or no sound went through, every
/// place gets what it held, and Windows' audio is started once more.
pub fn write(changes: &[Change], prove: Option<&str>) -> Exit {
    vanta_health::cleanup::take_rights();
    let mut windows = Windows;
    let was: Option<Vec<Change>> = changes
        .iter()
        .map(|c| {
            let value = windows.read(&c.target).ok()?;
            let target = c.target.clone();
            Some(Change { target, value })
        })
        .collect();
    let Some(mut was) = was else {
        return Exit::Failed;
    };
    let mut make = |changes: &[Change]| {
        let holds = changes.iter().filter(|c| c.value != Value::Missing);
        keys::make(holds.map(|c| &c.target));
        let made = windows.write(changes).iter().all(Option::is_none);
        keys::tidy(changes.iter().map(|c| &c.target));
        made
    };
    let mut end = if make(changes) {
        Exit::Done
    } else {
        Exit::Failed
    };
    if end == Exit::Done && service::restart().is_err() {
        end = Exit::Failed;
    }
    if let (Exit::Done, Some(guid)) = (end, prove) {
        end = match live::prove(guid, PROOF) {
            Ok(_) => Exit::Done,
            Err(live::Silence::NotLoaded) => Exit::MicrophoneAsBefore,
            Err(live::Silence::Gone) => Exit::MicrophoneGone,
            Err(live::Silence::Refused) => Exit::MicrophoneRefused,
            Err(live::Silence::Taken) => Exit::MicrophoneTaken,
        };
    }
    if end != Exit::Done {
        was.reverse();
        make(&was);
        let _ = service::restart();
        end = told(end, || prove.is_some_and(|guid| live::opens(guid, PROOF)));
    }
    end
}

/// Why it did not work, once everything is as it was. A microphone whose
/// effect Windows cannot load is one it does not open at all: when it
/// `opens` without the effect it was never gone.
fn told(end: Exit, opens: impl FnOnce() -> bool) -> Exit {
    if end == Exit::MicrophoneGone && opens() {
        Exit::MicrophoneAsBefore
    } else {
        end
    }
}

fn failed(failures: Vec<vanta_core::ledger::Failure>) -> Result<(), String> {
    failures.into_iter().next().map_or(Ok(()), |f| Err(f.why))
}

/// What turning it on for `guid` writes: the library, the microphone's
/// place, and whatever another microphone had before it was this one's.
fn wanted(
    ledger: &mut Ledger,
    sys: &dyn System,
    exe: &Path,
    guid: &str,
) -> Result<Vec<Change>, String> {
    leave_others(ledger, sys);
    let mut out = places::library(&library_beside(exe));
    for e in ledger.entries().iter().filter(|e| e.source == SOURCE) {
        if places::microphone_of(&e.target).is_some_and(|g| !g.eq_ignore_ascii_case(guid)) {
            out.push(Change {
                target: e.target.clone(),
                value: e.before.clone(),
            });
        }
    }
    out.extend(places::put(sys, guid)?);
    Ok(out)
}

/// Forgets the places of a microphone that somebody else wrote since (a
/// driver's update: its effects are its own again): what was there before
/// VANTA is of the old driver, and must not come back.
pub fn leave_others(ledger: &mut Ledger, sys: &dyn System) {
    // With effects of their own there, all but ours is theirs: what they
    // wrote may be just what VANTA had.
    let is_theirs = |e: &Entry| {
        let guid = places::microphone_of(&e.target)?;
        let now = sys.read(&e.target).ok()?;
        let written = now != e.after || places::made_anew(sys, guid);
        Some(written && !places::has_ours(&now))
    };
    let theirs: Vec<_> = ledger
        .entries()
        .iter()
        .filter(|e| e.source == SOURCE && is_theirs(e) == Some(true))
        .map(|e| e.target.clone())
        .collect();
    for target in theirs {
        ledger.forget(SOURCE, &target);
    }
}

/// Takes the effect out of Windows with the rights this program has,
/// whoever of this PC turned it on (the installer, as VANTA goes). Nothing
/// is touched where it is not.
pub fn take_out() -> Result<(), String> {
    let microphones: Vec<String> = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            places::CAPTURE,
            winreg::enums::KEY_READ | winreg::enums::KEY_WOW64_64KEY,
        )
        .map(|key| key.enum_keys().flatten().collect())
        .unwrap_or_default();
    let changes = places::leftovers(&Windows, &microphones);
    if changes.is_empty() || write(&changes, None) == Exit::Done {
        return Ok(());
    }
    Err("the microphone's effect could not be taken out of Windows".to_owned())
}

/// The microphone the effect is on, as the ledger in `dir` has it.
pub fn on(dir: &Path) -> Option<String> {
    let ledger = Ledger::open(dir, &Windows).ok()?;
    let guid = ledger
        .entries()
        .iter()
        .filter(|e| e.source == SOURCE)
        .find_map(|e| places::microphone_of(&e.target).map(str::to_owned));
    guid
}

/// The microphone as it was before VANTA, after the panic-restore hotkey
/// (`06` M7): the guard starts a process of its own for it, so that a VANTA
/// that hangs is not needed. The sound comes raw at once; the effect goes
/// with one administrator prompt, and Windows' audio is started again.
/// The process's exit code.
pub fn give_back() -> i32 {
    let (Ok(exe), Some(dir)) = (std::env::current_exe(), vanta_core::paths::data_dir()) else {
        return 1;
    };
    let Some(guid) = on(&dir) else {
        return 0;
    };
    if let Some(live) = live::Live::open(&guid) {
        live.page().stop(true);
    }
    match turn_off(&exe, &dir) {
        Ok(()) => {
            crate::log::info("the microphone was given back");
            0
        }
        Err(why) => {
            crate::log::error("the microphone was not given back", &why);
            1
        }
    }
}

/// The blocks of sound the effect has handled for the programs that listen
/// now, for the report (`06` M4); none while nobody listens.
pub fn figures(dir: &Path) -> Option<serde_json::Value> {
    let live = live::Live::open(&on(dir)?)?;
    let beats = live.page().beats().into_iter().flatten();
    let all: Vec<_> = beats
        .map(|b| {
            serde_json::json!({
                "state": format!("{:?}", b.state),
                "rate": b.rate,
                "channels": b.channels,
                "delay": b.delay,
                "blocks": b.beats,
                "missed": b.missed,
            })
        })
        .collect();
    Some(all.into())
}

/// What of it is no longer there, when the effect should be on `guid`.
pub fn missing(exe: &Path, guid: &str) -> Option<places::Missing> {
    places::missing(&Windows, guid, &library_beside(exe))
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_core::ledger::{Memory, Target, Value};

    const A: &str = "{4ed8903d-2c88-4eac-93e4-39b0bfe7475c}";
    const B: &str = "{5d16e8da-37a3-4657-8d52-57ffe97f4ef9}";

    fn exe() -> PathBuf {
        PathBuf::from(r"C:\Program Files\VANTA\vanta.exe")
    }

    fn put(ledger: &mut Ledger, sys: &mut Memory, guid: &str) {
        let changes = wanted(ledger, &*sys, &exe(), guid).unwrap();
        ledger.apply(sys, SOURCE, changes).unwrap();
    }

    /// The microphones with the effect.
    fn with_ours(sys: &Memory) -> Vec<String> {
        sys.state
            .iter()
            .filter(|(_, v)| places::has_ours(v))
            .filter_map(|(t, _)| places::microphone_of(t).map(str::to_owned))
            .collect()
    }

    #[test]
    fn another_microphone_chosen_gives_the_first_one_back() {
        let (mut ledger, mut sys) = (Ledger::in_memory(), Memory::default());
        put(&mut ledger, &mut sys, A);
        assert_eq!(with_ours(&sys), [A]);
        put(&mut ledger, &mut sys, B);
        assert_eq!(with_ours(&sys), [B]);
        let left = ledger
            .entries()
            .iter()
            .filter_map(|e| places::microphone_of(&e.target))
            .any(|g| g == A);
        assert!(!left, "nothing of the first one is remembered");
        ledger.undo(&mut sys, SOURCE).unwrap();
        assert!(sys.state.values().all(|v| *v == Value::Missing));
    }

    /// Windows opens no microphone whose effect it cannot load: the person is
    /// told of the effect, not of a microphone that went.
    #[test]
    fn a_microphone_that_opens_again_was_not_gone() {
        let asked = std::cell::Cell::new(0);
        let opens = |yes: bool| {
            asked.set(asked.get() + 1);
            yes
        };
        let gone = Exit::MicrophoneGone;
        assert_eq!(told(gone, || opens(true)), Exit::MicrophoneAsBefore);
        assert_eq!(told(gone, || opens(false)), gone);
        for other in [Exit::Failed, Exit::MicrophoneTaken] {
            assert_eq!(told(other, || opens(true)), other);
        }
        assert_eq!(asked.get(), 2, "nothing is waited for without need");
    }

    /// A driver's update writes the microphone's effects anew: turned off
    /// after that, the old driver's effects do not come back.
    #[test]
    fn what_a_driver_wrote_since_stays() {
        let (mut ledger, mut sys) = (Ledger::in_memory(), Memory::default());
        put(&mut ledger, &mut sys, A);
        let places: Vec<Target> = sys
            .state
            .keys()
            .filter(|t| places::microphone_of(t).is_some())
            .cloned()
            .collect();
        for place in &places {
            sys.state.insert(place.clone(), Value::sz("theirs"));
        }
        leave_others(&mut ledger, &sys);
        ledger.undo(&mut sys, SOURCE).unwrap();
        for place in &places {
            assert_eq!(sys.get(place), Value::sz("theirs"));
        }
        assert!(ledger.entries().is_empty());
        let rest = sys.state.iter().filter(|(t, _)| !places.contains(t));
        assert!(rest.into_iter().all(|(_, v)| *v == Value::Missing));
    }

    /// What the driver wrote may be what VANTA had there: the modes its
    /// effects work in. Without them they would no longer work.
    #[test]
    fn a_drivers_own_modes_stay_with_its_effects() {
        for place in places::looked_at(A) {
            let (mut ledger, mut sys) = (Ledger::in_memory(), Memory::default());
            put(&mut ledger, &mut sys, A);
            sys.state.insert(place.clone(), Value::sz("theirs"));
            let mut wanted = sys.clone();
            leave_others(&mut ledger, &sys);
            ledger.undo(&mut sys, SOURCE).unwrap();
            // Ours goes, wherever it still is.
            wanted
                .state
                .retain(|t, v| places::microphone_of(t).is_some() && !places::has_ours(v));
            sys.state.retain(|_, v| *v != Value::Missing);
            assert_eq!(sys.state, wanted.state);
            assert_eq!(sys.get(&place), Value::sz("theirs"));
        }
    }
}
