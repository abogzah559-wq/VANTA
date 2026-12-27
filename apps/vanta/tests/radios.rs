//! Wi-Fi and Bluetooth switched off and on again through the widgets
//! panel's own code (`04` S7: the radio switches are exercised on hardware
//! that has them, or stay hidden). Run by hand: it takes this PC off its
//! network for a moment, and puts each radio back as it found it.

#![cfg(windows)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use vanta::widgets::radios::{self, Kind, Radios};

/// What Windows says of the radios now.
fn now() -> Radios {
    let (tx, rx) = mpsc::channel();
    radios::refresh(move || {
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(10))
        .expect("Windows answers about the radios");
    radios::last()
}

/// Switches `kind` as the panel's switch does, and waits for Windows.
fn switch(kind: Kind, on: bool) {
    let (tx, rx) = mpsc::channel();
    radios::switch(kind, on, move || {
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(15))
        .expect("Windows switches the radio");
}

/// Whether `kind` reads `on` within `limit`.
fn until(kind: Kind, on: bool, limit: Duration) -> bool {
    let start = Instant::now();
    loop {
        if now().of(kind) == Some(on) {
            return true;
        }
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Whether a network reaches the internet again within `limit`.
fn online(limit: Duration) -> bool {
    let start = Instant::now();
    loop {
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "@(Get-NetConnectionProfile | Where-Object IPv4Connectivity -eq 'Internet').Count",
            ])
            .output();
        if out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() != "0") {
            return true;
        }
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Puts a radio back on, however the test ends.
struct Back(Kind);

impl Drop for Back {
    fn drop(&mut self) {
        if now().of(self.0) == Some(false) {
            switch(self.0, true);
        }
    }
}

#[test]
#[ignore = "switches this PC's radios off and on; run by hand"]
fn the_radios_switch_off_and_back_on() {
    let before = now();
    let mut tried = 0;
    for kind in [Kind::Bluetooth, Kind::WiFi] {
        if before.of(kind) != Some(true) {
            eprintln!("{}: not on here, not tried", kind.name());
            continue;
        }
        let _back = Back(kind);
        switch(kind, false);
        assert!(
            until(kind, false, Duration::from_secs(10)),
            "{} off",
            kind.name()
        );
        switch(kind, true);
        assert!(
            until(kind, true, Duration::from_secs(10)),
            "{} on again",
            kind.name()
        );
        if kind == Kind::WiFi {
            assert!(online(Duration::from_secs(90)), "online again");
        }
        tried += 1;
        eprintln!("{}: off and on again", kind.name());
    }
    assert!(tried > 0, "no radio to try here");
}
