//! Windows' thermal zones here, read only (a computer whose firmware
//! gives none reads none).

#![cfg(windows)]

use vanta_health::thermal::{summary, Zones};

#[test]
fn reads_the_zones_windows_counts() {
    // The counters are Windows' own: they open on any Windows.
    let mut zones = Zones::open().expect("the thermal zone counters");
    let read = zones.read();
    // Printed to be set beside `typeperf` (`--nocapture`).
    println!("{read:?}");
    for z in &read {
        assert!(z.name.starts_with('\\'), "{z:?}");
        assert!((1.0..=150.0).contains(&z.celsius), "{z:?}");
        assert!((0.0..=100.0).contains(&z.limit), "{z:?}");
    }
    let (hottest, _) = summary(&read);
    assert_eq!(hottest.is_some(), !read.is_empty());
    // Read again from the same counters.
    assert_eq!(zones.read().len(), read.len());
}
