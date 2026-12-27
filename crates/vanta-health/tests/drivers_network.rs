//! GPU & drivers and Network read on this computer, read only, figures
//! only: the drivers Device Manager shows and the connected adapters make
//! sense, and one echo to the router comes back.

#![cfg(windows)]

use vanta_health::drivers::{self, Kind};
use vanta_health::network::{self, PUBLIC, TIMEOUT_MS};

#[test]
fn reads_the_drivers_and_the_network() {
    let started = std::time::Instant::now();
    let d = drivers::read();
    let took = started.elapsed();
    let count = |k: Kind| d.iter().filter(|d| d.kind == k).count();
    println!(
        "drivers in {took:?}: graphics {}, sound {}, network {}, chipset {}",
        count(Kind::Graphics),
        count(Kind::Sound),
        count(Kind::Network),
        count(Kind::Chipset)
    );
    for x in &d {
        println!(
            "{:?} | {} | {} | {:?}",
            x.kind,
            drivers::vendor(&x.provider),
            x.version,
            x.date
        );
    }
    assert!(count(Kind::Graphics) >= 1, "a display adapter");
    assert!(d.iter().all(|x| !x.version.is_empty()));
    for c in drivers::chipsets(&d) {
        println!(
            "chipset {} x{} newest {} {:?}",
            c.vendor, c.devices, c.newest.version, c.newest.date
        );
    }

    let started = std::time::Instant::now();
    let n = network::read();
    println!("network in {:?}", started.elapsed());
    for a in &n.adapters {
        println!(
            "adapter: internet {} wireless {} rx {} tx {}",
            a.internet, a.wireless, a.receive, a.transmit
        );
    }
    println!("router: {}", n.router.is_some());
    assert!(n.adapters.iter().filter(|a| a.internet).count() <= 1);
    if let Some(router) = n.router {
        let rtt = network::echo(router, TIMEOUT_MS);
        println!("router echo: {rtt:?}");
        let public = network::echo(PUBLIC, TIMEOUT_MS);
        println!("public echo: {public:?}");
    }
}

/// Ten echoes to the router and to 1.1.1.1, one a second, as the card's
/// test sends them, beside `ping -n 10` run at the same time (by hand:
/// it takes 10 s and sends 20 packets).
#[test]
#[ignore = "by hand, beside ping -n 10"]
fn ten_echoes_beside_ping() {
    let router = network::read().router.expect("a router");
    let to_router = std::thread::spawn(move || {
        network::measure(
            network::PACKETS,
            network::EVERY,
            || network::echo(router, TIMEOUT_MS),
            |_| {},
        )
    });
    let public = network::measure(
        network::PACKETS,
        network::EVERY,
        || network::echo(PUBLIC, TIMEOUT_MS),
        |_| {},
    );
    let router = to_router.join().unwrap();
    for (what, e) in [("router", router), ("public", public)] {
        println!(
            "{what}: sent {} answered {} lost {}% average {:?} min {:?} max {:?}",
            e.sent,
            e.answered.len(),
            e.lost_percent(),
            e.average(),
            e.answered.iter().min(),
            e.answered.iter().max()
        );
    }
}
