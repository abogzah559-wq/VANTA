//! The microphone's effect (`06` M1) in Windows' own sound: the lab VM only
//! (`VANTA_VM=1`), one step at a time (`VANTA_STEP`), with the built
//! `vanta.exe` and `vanta_apo.dll` beside each other (`VANTA_EXE`). Windows
//! asks for rights at each step but `look`; what is heard is thrown away.
//!
//! Steps: `on` (turned on for the default microphone: the effect counts
//! blocks), `look` (is it on, and is anything missing), `off` (every value
//! under the microphones', the class' and Windows' sound's keys is as it
//! was before `on`), `gone` (the same, taken off by somebody else: the
//! panic-restore hotkey, `06` M7), `broken` (a library Windows cannot load: said, and
//! everything as it was).
#![cfg(windows)]
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use vanta::elevated;
use vanta::microphone::{self, live, places};
use vanta_shell::audio;

/// When a microphone was last used, and by whom: Windows' own notes, new
/// each time a program listens.
const LAST_USED: &str = "{194ef948-7cdb-403e-9f47-19418f7b24fd}";

/// What the effect may change, as Windows' own `reg` prints it.
fn registry() -> String {
    let keys = [
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture",
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Audio",
        r"HKLM\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects",
    ];
    let mut out = String::new();
    for key in keys {
        let said = Command::new("reg")
            .args(["query", key, "/s"])
            .output()
            .unwrap();
        for line in String::from_utf8_lossy(&said.stdout).lines() {
            if !line.contains(LAST_USED) {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    let class = format!(r"HKLM\SOFTWARE\Classes\CLSID\{}", places::CLASS);
    let there = Command::new("reg")
        .args(["query", &class])
        .output()
        .unwrap();
    out.push_str(if there.status.success() {
        "class"
    } else {
        "no class"
    });
    out
}

/// [`registry`] once the microphone `guid` was in use: Windows writes what
/// it can do there then, and forgets it when its sound starts again.
fn registry_in_use(guid: &str) -> String {
    let _ = live::prove(guid, Duration::from_secs(1));
    registry()
}

/// The lines only one of them has.
fn differences(a: &str, b: &str) -> Vec<String> {
    let only = |a: &str, b: &str, mark: &str| -> Vec<String> {
        let there: Vec<&str> = b.lines().collect();
        a.lines()
            .filter(|l| !there.contains(l))
            .map(|l| format!("{mark} {l}"))
            .collect()
    };
    let mut out = only(a, b, "-");
    out.extend(only(b, a, "+"));
    out
}

/// The default microphone, once Windows' sound says which.
fn default_microphone() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    let _watch = audio::watch(move |s| {
        let _ = tx.send(s.input.devices.clone());
    });
    loop {
        let all = rx.recv_timeout(Duration::from_secs(20)).expect("the sound");
        if let Some(d) = all.iter().find(|d| d.is_default) {
            return places::guid_of(&d.id).expect("a microphone").to_owned();
        }
    }
}

/// VANTA's own hold of Windows' sound outlives the restart of its services:
/// the volume changes, and the change is heard of.
fn the_sound_is_followed(states: &std::sync::mpsc::Receiver<audio::State>) {
    let Some(last) = states.try_iter().last() else {
        panic!("nothing heard of the sound");
    };
    println!(
        "after the restart: {:?}",
        (last.output.available, last.output.volume)
    );
    let to = if last.output.volume > 50 { 40 } else { 60 };
    for (wanted, name) in [(to, "changed"), (last.output.volume, "back")] {
        audio::set_volume(audio::Flow::Output, wanted).unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(3);
        let heard = loop {
            let left = end.saturating_duration_since(std::time::Instant::now());
            match states.recv_timeout(left) {
                Ok(s) if s.output.volume == wanted => break true,
                Ok(_) => {}
                Err(_) => break false,
            }
        };
        assert!(heard, "the volume {name} and nobody was told");
    }
}

fn exe() -> PathBuf {
    PathBuf::from(std::env::var_os("VANTA_EXE").expect("VANTA_EXE"))
}

fn turn_on(exe: &Path, dir: &Path, guid: &str) -> Result<(), String> {
    let begun = std::time::Instant::now();
    let made = microphone::turn_on(exe, dir, guid);
    println!("turning on took {:?}: {made:?}", begun.elapsed());
    made
}

#[test]
#[ignore = "changes Windows' sound and shows its administrator prompt: the lab VM only"]
fn the_effect_in_windows_sound() {
    assert_eq!(
        std::env::var("VANTA_VM").as_deref(),
        Ok("1"),
        "the lab VM only"
    );
    let exe = exe();
    let dir = exe.with_file_name("microphone-test");
    std::fs::create_dir_all(&dir).unwrap();
    let before = dir.join("before.txt");
    let guid = default_microphone();
    println!(
        "microphone {guid}, sound's own process 64-bit: {}",
        cfg!(target_pointer_width = "64")
    );
    match std::env::var("VANTA_STEP").as_deref() {
        Ok("on") => {
            std::fs::write(&before, registry_in_use(&guid)).unwrap();
            let (tx, states) = std::sync::mpsc::channel();
            let _watch = audio::watch(move |s| {
                let _ = tx.send(s.clone());
            });
            turn_on(&exe, &dir, &guid).unwrap();
            the_sound_is_followed(&states);
            for line in differences(&std::fs::read_to_string(&before).unwrap(), &registry()) {
                println!("{line}");
            }
            assert_eq!(microphone::on(&dir).as_deref(), Some(&*guid));
            assert_eq!(microphone::missing(&exe, &guid), None);
            println!("{:?}", live::prove(&guid, Duration::from_secs(5)).unwrap());
        }
        Ok("look") => {
            println!("on: {:?}", microphone::on(&dir));
            println!("missing: {:?}", microphone::missing(&exe, &guid));
            println!("sound: {:?}", live::prove(&guid, Duration::from_secs(5)));
        }
        Ok(step @ ("off" | "gone")) => {
            if step == "off" {
                microphone::turn_off(&exe, &dir).unwrap();
            }
            assert_eq!(microphone::on(&dir), None);
            let now = registry_in_use(&guid);
            let left = differences(&std::fs::read_to_string(&before).unwrap(), &now);
            assert!(left.is_empty(), "{left:#?}");
            println!("as it was");
        }
        Ok("broken") => {
            let was = registry_in_use(&guid);
            // Beside another copy of the program lies a library that is none.
            let other = dir.join("other");
            std::fs::create_dir_all(&other).unwrap();
            let copy = other.join("vanta.exe");
            std::fs::copy(&exe, &copy).unwrap();
            std::fs::write(other.join(places::LIBRARY), b"not a library").unwrap();
            let made = turn_on(&copy, &dir, &guid);
            assert_eq!(made.unwrap_err(), elevated::AS_BEFORE);
            let left = differences(&was, &registry_in_use(&guid));
            assert!(left.is_empty(), "{left:#?}");
            assert_eq!(microphone::on(&dir), None);
        }
        other => panic!("VANTA_STEP: {other:?}"),
    }
}
