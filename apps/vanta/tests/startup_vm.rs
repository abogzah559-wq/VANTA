//! Device health's Startup (`07` P7) on a real Windows 11: the lab VM only
//! (`VANTA_VM=1`), one step at a time (`VANTA_STEP`), by a script that
//! makes the entries first (`p74-setup.cmd`: one in each place, each
//! starting its own copy of this program, which runs one of the
//! `lab_app_*` programs below) and takes pictures of Task Manager and
//! Settings between the steps.
//!
//! Steps: `read` (what the card lists), `off` (every entry turned off as
//! its switch does, through the ledger; `VANTA_EXE` names the
//! `vanta.exe` copied there, which the places that need rights go
//! through), `on` (each switch again: Windows holds what it held before
//! and the ledger is empty), `measure` (after a sign-in, what each entry
//! used in its first 90 seconds, as the card's measure counts it).

#![cfg(windows)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use vanta::home::health_startup::{change, is_on, source};
use vanta_core::ledger::windows::Windows;
use vanta_core::ledger::{Hive, Ledger, System, Target};
use vanta_health::startup::{self, Entry, Place};

/// The lab's entries: the copies `p74-setup.cmd` makes, by their names.
fn lab(entries: Vec<Entry>) -> Vec<Entry> {
    entries
        .into_iter()
        .filter(|e| e.name.contains("VantaLab"))
        .collect()
}

fn read() -> Vec<Entry> {
    lab(startup::entries(&["VantaLabAgent".to_owned()]))
}

/// What Windows holds for `e`'s on or off (Task Manager and Settings
/// write it when they first list an entry).
fn approved(e: &Entry) -> Option<Result<vanta_core::ledger::Value, String>> {
    e.place.approved().map(|(machine, key)| {
        Windows.read(&Target::Registry {
            hive: if machine { Hive::Machine } else { Hive::User },
            key: key.to_owned(),
            name: e.name.clone(),
        })
    })
}

fn show(entries: &[Entry]) {
    for e in entries {
        let approved = approved(e);
        println!(
            "entry: {} on={} delayed={} program={:?} label={:?} approved={approved:?}",
            e.id(),
            e.on,
            e.delayed,
            e.program,
            e.label
        );
    }
}

#[test]
#[ignore = "changes what starts with Windows: the lab VM only"]
fn vm_step() {
    assert_eq!(
        std::env::var("VANTA_VM").as_deref(),
        Ok("1"),
        "the lab VM only"
    );
    let step = std::env::var("VANTA_STEP").expect("VANTA_STEP");
    let dir = PathBuf::from(std::env::var("VANTA_LAB_DIR").expect("VANTA_LAB_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = PathBuf::from(std::env::var("VANTA_EXE").expect("VANTA_EXE"));
    let entries = read();
    println!("elevated: {}", vanta::elevation::is_elevated());
    show(&entries);
    let places: Vec<Place> = entries.iter().map(|e| e.place).collect();
    for place in [
        Place::UserRun,
        Place::MachineRun,
        Place::MachineRun32,
        Place::UserFolder,
        Place::CommonFolder,
        Place::Task,
        Place::Service,
    ] {
        assert!(places.contains(&place), "{place:?} listed");
    }
    match step.as_str() {
        "read" => {}
        "off" | "on" => {
            let on = step == "on";
            let first = dir.join("before.json");
            if !on {
                let held: std::collections::BTreeMap<String, String> = entries
                    .iter()
                    .map(|e| (e.id(), format!("{:?}", approved(e))))
                    .collect();
                std::fs::write(&first, serde_json::to_string(&held).unwrap()).unwrap();
            }
            for e in &entries {
                let done = vanta::elevated::switch_with(
                    &exe,
                    &dir,
                    &source(e),
                    change(e, on, startup::now()),
                    |held| is_on(e, held) == on,
                );
                println!("switch {} {step}: {done:?}", e.id());
                assert_eq!(done, Ok(()), "{}", e.id());
            }
            let after = read();
            println!("--- after");
            show(&after);
            for e in &after {
                assert_eq!(e.on, on, "{}", e.id());
            }
            let ledger = Ledger::open(&dir, &Windows).unwrap();
            println!("ledger: {} entries", ledger.entries().len());
            if on {
                assert!(ledger.entries().is_empty(), "everything taken back");
                // What Windows held before the first switch, again.
                let before: std::collections::BTreeMap<String, String> =
                    serde_json::from_slice(&std::fs::read(&first).unwrap()).unwrap();
                for e in &after {
                    assert_eq!(
                        before.get(&e.id()),
                        Some(&format!("{:?}", approved(e))),
                        "{}",
                        e.id()
                    );
                }
            }
        }
        "measure" => {
            let logon = startup::logon().expect("signed in");
            let until = logon + startup::WINDOW_SECS * startup::TICKS;
            let now = startup::now();
            println!(
                "logon: {logon} ({} s ago)",
                (now.saturating_sub(logon)) / startup::TICKS
            );
            assert!(now > until, "measure after the first 90 s");
            let used = startup::attribute(
                &entries,
                &startup::service_pids(),
                &startup::processes(),
                logon,
                until,
            );
            for e in &entries {
                match used.get(&e.id()) {
                    Some(u) => println!(
                        "used: {} cpu_ms={} io={} impact={:?}",
                        e.id(),
                        u.cpu_ms,
                        u.io,
                        startup::impact(*u)
                    ),
                    None => println!("used: {} not measured", e.id()),
                }
            }
        }
        other => panic!("no step {other}"),
    }
}

/// What a program that starts with Windows does: `cpu` of processor time,
/// `bytes` written and read back, then it stays (Windows' measure and the
/// card's count what runs).
fn busy(cpu: Duration, bytes: usize) {
    let start = Instant::now();
    let mut x = 1u64;
    while start.elapsed() < cpu {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
    }
    std::hint::black_box(x);
    if bytes > 0 {
        let path = std::env::temp_dir().join(format!("vanta-lab-app-{}.bin", std::process::id()));
        std::fs::write(&path, vec![7u8; bytes]).unwrap();
        std::hint::black_box(std::fs::read(&path).unwrap());
        let _ = std::fs::remove_file(&path);
    }
    std::thread::sleep(Duration::from_secs(300));
}

#[test]
#[ignore = "a program that starts with Windows in the lab VM"]
fn lab_app_high() {
    busy(Duration::from_millis(2_000), 4 << 20);
}

#[test]
#[ignore = "a program that starts with Windows in the lab VM"]
fn lab_app_medium() {
    busy(Duration::from_millis(500), 1 << 20);
}

#[test]
#[ignore = "a program that starts with Windows in the lab VM"]
fn lab_app_low() {
    busy(Duration::from_millis(50), 64 << 10);
}
