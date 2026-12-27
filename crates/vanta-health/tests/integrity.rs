//! System integrity read on this computer, read only: what Windows keeps
//! (its build, Windows Update's last search, the restart flags, the System
//! log and Device Manager's problem codes) makes sense.

#![cfg(windows)]

use std::time::{SystemTime, UNIX_EPOCH};

use vanta_health::integrity::read;

#[test]
fn reads_what_windows_keeps() {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let i = read(now);
    let build = i.build.as_ref().expect("the build in the registry");
    assert!(build.build >= 10_240, "{build:?}");
    let up = i.up_since.expect("the up time");
    assert!(up < now && up > now - 400 * 86_400);
    let errors = i.errors.as_ref().expect("the System log");
    if let Some(from) = errors.log_from {
        assert!(from <= now);
    }
    if let Some(start) = i.last_start {
        // The latest start is the last full one or later.
        assert!(start.at + 120 >= up, "{start:?} {up}");
    }
    let devices = i.devices.as_ref().expect("Device Manager's list");
    assert!(devices.iter().all(|d| d.code > 0));
    // Figures only (a device's name can be a person's): `--nocapture`.
    println!(
        "build {}.{} {} {}; updates {:?}; restart {:?}; last start {:?}; up since {up}; errors {:?}; devices with a problem {} (codes {:?})",
        build.build,
        build.revision,
        build.version,
        build.edition,
        i.updates
            .as_ref()
            .map(|u| (u.waiting.len(), u.optional.len(), u.checked)),
        i.restart,
        i.last_start,
        errors,
        devices.len(),
        devices.iter().map(|d| d.code).collect::<Vec<_>>()
    );
}
