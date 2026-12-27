//! The NVIDIA card's driver library here, read only (a computer without
//! one reads nothing).

#![cfg(windows)]

use vanta_core::nvml::{Nvml, Wanted};

#[test]
fn reads_what_the_cards_driver_gives() {
    let Some(nvml) = Nvml::load() else {
        return;
    };
    let Some(r) = nvml.read_only(Wanted::ALL) else {
        return;
    };
    // Printed to be set beside `nvidia-smi` (`--nocapture`).
    println!("{r:?}");
    assert!(r.temp.is_none_or(|t| (1.0..=150.0).contains(&t)));
    assert!(r.fan.is_none_or(|f| (0.0..=100.0).contains(&f)));
    assert!(r.hot.is_some(), "the driver says why it slows the card");
}
