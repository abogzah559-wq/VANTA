//! Memory as Windows counts it here, read only; and, in the lab VM only
//! (`VANTA_VM=1`), freeing memory taking back what a program holds and is
//! not using. Freeing is never run elsewhere: it would touch every program
//! of the account that runs the tests.

#![cfg(windows)]

use std::process::{Child, Command};
use std::time::Duration;
use vanta_health::memory::{self, Managed};

const MB: u64 = 1 << 20;

#[test]
fn reads_what_windows_counts() {
    let u = memory::usage().expect("the memory's totals");
    assert!(u.total > 512 * MB);
    assert!(u.available <= u.total);
    assert!(u.committed <= u.commit_limit);
    let standby = u.standby.expect("the standby list, read without rights");
    assert!(standby <= u.available, "standby is counted as available");
    // The page files as Windows lists them, and as the counters see them.
    let files = memory::page_files();
    let managed = memory::managed(&memory::paging_files());
    if managed == Managed::None {
        assert!(files.is_empty());
    }
    for f in &files {
        assert!(f.path.to_lowercase().ends_with("pagefile.sys"), "{f:?}");
        assert!(
            (0.0..=100.0).contains(&f.usage) && f.usage <= f.peak + 0.5,
            "{f:?}"
        );
        assert!(f.drive().is_some());
    }
    // The programs holding the most, this one among them as it runs.
    let top = memory::consumers_now(50);
    // Printed to be set beside Windows' own figures (`--nocapture`).
    println!("{u:?}\npage files {files:?} {managed:?}");
    for c in top.iter().take(5) {
        println!("{} x{} {}", c.name, c.processes, c.bytes);
    }
    assert!(!top.is_empty());
    assert!(top.windows(2).all(|w| w[0].bytes >= w[1].bytes));
    assert!(top.iter().any(|c| c.path.is_some()), "a file is found");
}

/// What a process holds, in its private working set (the counters' figure).
fn holds(name: &str) -> u64 {
    memory::consumers_now(500)
        .into_iter()
        .find(|c| c.name.eq_ignore_ascii_case(name))
        .map_or(0, |c| c.bytes)
}

/// This test's file run again as a program that holds memory it does not
/// use.
fn holder() -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "a_holder_of_memory", "--nocapture"])
        .env("VANTA_MEMORY_HOLDER", "1")
        .spawn()
        .unwrap()
}

#[test]
#[ignore = "run as the holder by the VM test"]
fn a_holder_of_memory() {
    if std::env::var("VANTA_MEMORY_HOLDER").as_deref() != Ok("1") {
        return;
    }
    // Every page written once (a fill, quick even unoptimised), then left
    // alone.
    let held = vec![7u8; (300 * MB) as usize];
    std::thread::sleep(Duration::from_secs(120));
    assert_eq!(held[12345], 7);
}

#[test]
#[ignore = "the lab VM only: VANTA_VM=1 (it frees every program of the account)"]
fn vm_free_memory_gives_back_what_a_program_holds() {
    if std::env::var("VANTA_VM").as_deref() != Ok("1") {
        return;
    }
    let mut child = holder();
    let name = std::env::current_exe()
        .unwrap()
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    // Until the holder has written it all (a busy machine is slow).
    let mut before = 0;
    for _ in 0..90 {
        std::thread::sleep(Duration::from_secs(1));
        before = holds(&name);
        if before >= 300 * MB {
            break;
        }
    }
    let trimmed = memory::trim();
    std::thread::sleep(Duration::from_secs(1));
    let after = holds(&name);
    child.kill().unwrap();
    let _ = child.wait();
    println!(
        "holder before {before} after {after}; freed {} from {} processes",
        trimmed.freed, trimmed.processes
    );
    assert!(before >= 300 * MB, "the holder holds what it wrote");
    assert!(after < 20 * MB, "it gave it back");
    assert!(
        trimmed.freed >= before - after,
        "what was given back is counted"
    );
}
