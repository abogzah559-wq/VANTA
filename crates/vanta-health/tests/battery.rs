//! The batteries as Windows' battery driver gives them here, and Windows'
//! own battery report beside them (read only; a computer with no battery
//! reads none and has nothing to compare).

#![cfg(windows)]

use vanta_health::battery;

#[test]
fn reads_what_windows_battery_report_reads() {
    let batteries = battery::read();
    // Printed to be set beside Windows' own figures (`--nocapture`).
    println!("{batteries:?}");
    for b in &batteries {
        assert!(b.design > 0 && b.full > 0, "{b:?}");
        if let Some(wear) = b.wear() {
            assert!((0.0..100.0).contains(&wear), "{b:?}");
        }
        if let Some(charge) = b.charge() {
            assert!((0.0..=100.0).contains(&charge), "{b:?}");
        }
    }
    let Some(first) = batteries.first() else {
        return;
    };
    // The report is Windows' own, written without rights; its record of
    // this battery ends with the capacity the battery gives now, near
    // enough (it is written once a day).
    let report = battery::report().expect("Windows' battery report");
    println!("{report:?}");
    if let Some((_, full)) = report.first {
        assert!(full > 0 && full <= first.design * 2, "{report:?}");
    }
    if let Some(life) = report.life {
        assert!(!life.full.is_zero() && !life.design.is_zero());
    }
    // The report's file is VANTA's own and is gone.
    let file = std::env::temp_dir().join(format!("vanta-battery-{}.xml", std::process::id()));
    assert!(!file.exists());
}
