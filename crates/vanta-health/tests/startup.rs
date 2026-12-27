//! What starts with Windows here, read only, and what it used at sign-in
//! as the measure counts it now (`--nocapture` prints it).

#![cfg(windows)]

use vanta_health::startup::{self, Place, TICKS, WINDOW_SECS};

#[test]
fn reads_what_starts_with_windows() {
    let all = startup::entries(&[]);
    let windows = std::path::PathBuf::from(std::env::var("SystemRoot").unwrap());
    for e in &all {
        println!("{:?} on={} {} -> {:?}", e.place, e.on, e.id(), e.program);
        assert!(!e.name.is_empty());
        if e.place == Place::Service {
            let p = e.program.as_deref().unwrap();
            assert!(!startup::windows_own(p, &windows), "{p:?}");
            assert!(e.on, "only services that start with Windows");
        }
        if e.place == Place::Task {
            assert!(!e.name.to_ascii_lowercase().starts_with(r"\microsoft\"));
        }
    }
    // Each entry once.
    let mut ids: Vec<String> = all.iter().map(startup::Entry::id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), all.len());

    // Sign-in is before now; processes are seen with their start.
    let logon = startup::logon().expect("this session's sign-in");
    let now = startup::now();
    assert!(logon < now);
    let procs = startup::processes();
    assert!(procs.iter().any(|p| p.pid == std::process::id()));
    assert!(procs.iter().all(|p| p.created <= now));
    let used = startup::attribute(
        &all,
        &startup::service_pids(),
        &procs,
        logon,
        logon + WINDOW_SECS * TICKS,
    );
    for (id, u) in &used {
        println!("{id}: {u:?} {:?}", startup::impact(*u));
    }
}
