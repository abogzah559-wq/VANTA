//! The Device health page (`07` P7) with its drives stood in for
//! ([`vanta::home::health::use_fake`]), the elevated optimiser too
//! ([`vanta::home::health::use_optimiser`]), and Cleanup's measuring and
//! cleaning ([`vanta::home::health_clean::use_fakes`]), and the memory's
//! reading and freeing ([`vanta::home::health_memory::use_fakes`]), and
//! what starts with Windows and its switches
//! ([`vanta::home::health_startup::use_fakes`]), and the battery
//! ([`vanta::home::health_battery::use_fakes`]) and the temperatures
//! ([`vanta::home::health_heat::use_fake`], given by the test), and
//! System integrity's reading and Windows' tools it opens
//! ([`vanta::home::health_integrity::use_fakes`]), the drivers' reading
//! and the pages Check opens ([`vanta::home::health_drivers::use_fakes`]),
//! and the adapters' reading and the echoes
//! ([`vanta::home::health_network::use_fakes`]): nothing reads a drive
//! or the battery, nothing is measured, deleted, freed or switched, no
//! administrator prompt shows, no tool of Windows or page opens and no
//! packet goes out. The weekly check's reading is stood in for too
//! ([`vanta::home::health_weekly::use_fake`]); its alert shows on the main
//! screen for a moment, as it does for the user.
//! The page in a window of its own, off the screen.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use vanta::home::alert_watch;
use vanta::home::health::{self, Care, Cared, Found, Optimised};
use vanta::home::health_battery;
use vanta::home::health_clean::{self, Cleaned, Row};
use vanta::home::health_drivers::{self, OPTIONAL_UPDATES};
use vanta::home::health_heat::{self, Heat};
use vanta::home::health_integrity::{self, Tool};
use vanta::home::health_memory::{self, Seen, Top};
use vanta::home::health_network;
use vanta::home::health_report::{self, Format};
use vanta::home::health_score::Read;
use vanta::home::health_startup::{self, Shown};
use vanta::home::health_weekly;
use vanta::home::pages;
use vanta::home::settings::{Place, SettingsWindow};
use vanta::home::toasts;
use vanta::i18n::tr;
use vanta_health::battery::{Battery, Chemistry, Day, Life, Power, Report};
use vanta_health::cleanup::{Browser, Size, What};
use vanta_health::drivers::{Driver, Kind, INTEL_PLACEHOLDER};
use vanta_health::drives::{AtaStats, Bus, Drive, NvmeLog, Volume};
use vanta_health::integrity::{
    Boot, Build, DriveError, Errors, Integrity, Problem, Restart, Start, Updates,
};
use vanta_health::memory::{Managed, PageFile, Trimmed, Usage};
use vanta_health::network::{Adapter, Network};
use vanta_health::startup::{Entry, Place as Where, Use};
use vanta_ui::layout::Direction;
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::picture::Pixels;
use vanta_ui::widgets::{Access, Role};

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

const PAGE: &str = "Device health";
const VK_SPACE: u16 = 0x20;
const GB: u64 = 1 << 30;

/// An NVMe drive with Windows on it: what this laptop's says.
fn nvme() -> Drive {
    let mut log = [0u8; 512];
    log[1..3].copy_from_slice(&313u16.to_le_bytes());
    log[3] = 100;
    log[4] = 10;
    log[5] = 3;
    log[48..64].copy_from_slice(&34_980_000u128.to_le_bytes());
    log[128..144].copy_from_slice(&565u128.to_le_bytes());
    log[144..160].copy_from_slice(&120u128.to_le_bytes());
    Drive {
        number: 0,
        model: "Fast NVMe 512GB".into(),
        bus: Bus::Nvme,
        solid: Some(true),
        size: 477 * GB,
        volumes: vec![
            Volume {
                letter: 'C',
                total: 120 * GB,
                free: 16 * GB,
                ntfs: true,
            },
            Volume {
                letter: 'D',
                total: 337 * GB,
                free: 19 * GB,
                ntfs: false,
            },
        ],
        health: Some(NvmeLog::parse(&log).unwrap().health()),
        trim: Some(true),
    }
}

/// A hard disk with sectors moved and waiting.
fn disk() -> Drive {
    let page = |number: u8, values: &[(usize, u64)]| {
        let mut p = vec![0u8; 512];
        p[2] = number;
        for (at, v) in values {
            p[*at..*at + 8].copy_from_slice(&((0b11u64 << 62) | v).to_le_bytes());
        }
        (number, p)
    };
    let stats = AtaStats::parse(&[
        page(1, &[(16, 21_000), (24, 90_000_000_000)]),
        page(3, &[(32, 8), (56, 2)]),
        page(5, &[(8, 38)]),
    ]);
    Drive {
        number: 1,
        model: "Big Disk 2TB".into(),
        bus: Bus::Sata,
        solid: Some(false),
        size: 1863 * GB,
        volumes: vec![Volume {
            letter: 'E',
            total: 1863 * GB,
            free: 700 * GB,
            ntfs: true,
        }],
        health: Some(stats.health()),
        trim: Some(false),
    }
}

/// A USB drive that says nothing of its health.
fn usb() -> Drive {
    Drive {
        number: 2,
        model: "Pocket Drive".into(),
        bus: Bus::Usb,
        solid: None,
        size: 931 * GB,
        volumes: Vec::new(),
        health: None,
        trim: None,
    }
}

const MB: u64 = 1 << 20;

/// What Cleanup measures here: every row, Windows' own temporary files
/// unseen.
fn rows() -> Vec<Row> {
    let row = |what: What, bytes: Option<u64>| Row {
        what,
        size: bytes.map(|bytes| Size {
            bytes,
            files: u64::from(bytes > 0),
            partly: false,
        }),
    };
    vec![
        row(What::Temp, Some(3 * MB / 2)),
        row(What::WindowsTemp, None),
        row(What::UpdateCache, Some(900 * MB)),
        row(What::DeliveryOptimisation, Some(0)),
        row(What::Thumbnails, Some(40 * MB)),
        row(What::CrashDumps, Some(3 * MB)),
        row(What::ShaderCaches, Some(250 * MB)),
        row(What::Browser(Browser::Edge), Some(300 * MB)),
        row(What::Replay, Some(0)),
        row(What::RecycleBin, Some(2 * GB)),
        row(What::Downloads, Some(0)),
        row(What::WindowsOld, Some(12 * GB)),
    ]
}

/// What was asked to be cleaned, each time.
type Asked = Arc<Mutex<Vec<Vec<What>>>>;

/// The stand-ins while it lives; the Cleanup ticks as at first.
struct Lab {
    cleaned: Asked,
    measured: Arc<Mutex<u32>>,
    freed: Arc<Mutex<u32>>,
    memory_read: Arc<Mutex<u32>>,
    /// The switches asked: the entry's id and on or off.
    switched: Arc<Mutex<Vec<(String, bool)>>>,
    startup_read: Arc<Mutex<u32>>,
    /// What the next switch answers.
    switch_answer: Arc<Mutex<Result<(), String>>>,
    /// Windows' tools System integrity was asked to open.
    opened: Arc<Mutex<Vec<Tool>>>,
    /// The pages Check was asked to open.
    links: Arc<Mutex<Vec<String>>>,
    /// Where each echo went.
    pings: Arc<Mutex<Vec<Ipv4Addr>>>,
    /// While true, the echoes wait: a test that looks at the page
    /// meanwhile is not in a race with them.
    held: Arc<(Mutex<bool>, Condvar)>,
}

fn day(year: u16, month: u8, day: u8) -> Day {
    Day { year, month, day }
}

fn drivers() -> Vec<Driver> {
    let d = |kind, device: &str, provider: &str, version: &str, date| Driver {
        kind,
        device: device.into(),
        provider: provider.into(),
        version: version.into(),
        date: Some(date),
    };
    vec![
        d(
            Kind::Graphics,
            "Intel Graphics 770",
            "Intel Corporation",
            "31.0.101.5333",
            day(2024, 2, 7),
        ),
        d(
            Kind::Graphics,
            "NVIDIA Card 9000",
            "NVIDIA",
            "32.0.15.6094",
            day(2024, 8, 14),
        ),
        d(
            Kind::Sound,
            "Realtek Audio",
            "Realtek Semiconductor Corp.",
            "6.0.9549.1",
            day(2023, 6, 30),
        ),
        d(
            Kind::Network,
            "Intel Ethernet I225-V",
            "Intel",
            "1.1.3.28",
            day(2022, 3, 8),
        ),
        d(
            Kind::Chipset,
            "PCI Express Root Port",
            "INTEL",
            "10.1.27.2",
            INTEL_PLACEHOLDER,
        ),
        d(
            Kind::Chipset,
            "Management Engine Interface",
            "Intel",
            "2406.5.5.0",
            day(2024, 2, 8),
        ),
        d(
            Kind::Chipset,
            "SMBus",
            "Intel",
            "10.1.27.2",
            INTEL_PLACEHOLDER,
        ),
        d(
            Kind::Chipset,
            "PCI standard host bridge",
            "Microsoft",
            "10.0.26100.1",
            day(2006, 6, 21),
        ),
    ]
}

const ROUTER: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 1);

fn network() -> Network {
    Network {
        adapters: vec![
            Adapter {
                name: "Wi-Fi".into(),
                description: "Maker Wi-Fi 6 card".into(),
                receive: 866_700_000,
                transmit: 866_700_000,
                internet: true,
                wireless: true,
            },
            Adapter {
                name: "Ethernet".into(),
                description: "Maker 2.5G Ethernet".into(),
                receive: 2_500_000_000,
                transmit: 2_500_000_000,
                internet: false,
                wireless: false,
            },
        ],
        router: Some(ROUTER),
    }
}

fn entry(place: Where, name: &str, on: bool) -> Entry {
    Entry {
        place,
        name: name.to_owned(),
        command: String::new(),
        program: None,
        label: None,
        on,
        delayed: false,
    }
}

/// A square of one colour, as a program's icon.
fn icon(bgr: [u8; 3]) -> Option<Pixels> {
    let side = 32;
    let mut bgra = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let inside = (4..28).contains(&x) && (4..28).contains(&y);
            if inside {
                bgra.extend([bgr[0], bgr[1], bgr[2], 255]);
            } else {
                bgra.extend([0, 0, 0, 0]);
            }
        }
    }
    Some(Pixels {
        width: side as u32,
        height: side as u32,
        bgra,
    })
}

/// What starts with Windows as the card is given it.
fn startup() -> health_startup::Found {
    let colours = std::cell::Cell::new(0);
    let shown = |e: Entry, name: &str, maker: Option<&str>| {
        let n = colours.get();
        colours.set(n + 1);
        Shown {
            entry: e,
            name: name.to_owned(),
            maker: maker.map(str::to_owned),
            icon: icon(
                [
                    [200, 120, 40],
                    [40, 160, 220],
                    [90, 180, 90],
                    [160, 80, 160],
                ][n % 4],
            ),
        }
    };
    health_startup::Found {
        shown: vec![
            shown(
                entry(Where::UserRun, "Chat", true),
                "Chat",
                Some("Chat Inc"),
            ),
            shown(entry(Where::CommonFolder, "Tool.lnk", false), "Tool", None),
            shown(
                entry(Where::Task, r"\Vendor\Updater", true),
                "Vendor Updater",
                Some("Vendor"),
            ),
            shown(
                entry(Where::Service, "agent", true),
                "Vendor Agent",
                Some("Vendor"),
            ),
        ],
        used: [
            (
                "user-run:Chat".to_owned(),
                Use {
                    cpu_ms: 2_400,
                    io: 40 * MB,
                },
            ),
            (
                r"task:\Vendor\Updater".to_owned(),
                Use {
                    cpu_ms: 100,
                    io: 50 * 1024,
                },
            ),
            ("service:agent".to_owned(), Use { cpu_ms: 500, io: 0 }),
        ]
        .into(),
    }
}

/// The memory as the card is given it: 16 GB, 10 in use.
fn memory() -> Seen {
    Seen {
        usage: Some(Usage {
            total: 16 * GB,
            available: 6 * GB,
            committed: 14 * GB,
            commit_limit: 32 * GB,
            standby: Some(4 * GB),
        }),
        page_files: vec![PageFile {
            path: r"C:\pagefile.sys".into(),
            usage: 9.2,
            peak: 76.6,
        }],
        managed: Managed::Windows,
        top: vec![
            Top {
                name: "Brave Browser".into(),
                processes: 3,
                bytes: 600 * MB,
            },
            Top {
                name: "Antimalware Service Executable".into(),
                processes: 1,
                bytes: 180 * MB,
            },
        ],
    }
}

/// Seconds since 1970, now.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// Windows as System integrity is given it: an update and a driver
/// waiting, a restart needed, up two days, two drive errors and a
/// corrected hardware error, two devices with a problem.
fn integrity() -> Integrity {
    let now = now();
    let mut drives = std::collections::BTreeMap::new();
    drives.insert(DriveError::Retried, 2);
    Integrity {
        build: Some(Build {
            version: "26H2".into(),
            build: 26_300,
            revision: 7462,
            edition: "Professional".into(),
        }),
        updates: Some(Updates {
            waiting: vec!["2026-12 Cumulative Update for Windows 11 (KB5070001)".into()],
            optional: vec!["Maker - Extension - 1.2.3".into()],
            checked: Some(now - 60),
        }),
        restart: vec![Restart::WindowsUpdate, Restart::Files(3)],
        last_start: Some(Start {
            at: now - 90,
            how: Boot::Fast,
        }),
        up_since: Some(now - (2 * 86_400 + 8 * 3600 + 120)),
        errors: Some(Errors {
            drives,
            last_drive: Some(now - 60),
            corrected: 1,
            uncorrected: 0,
            last_hardware: Some(now - 60),
            log_from: None,
        }),
        devices: Some(vec![
            Problem {
                name: "Fingerprint sensor".into(),
                code: 28,
            },
            Problem {
                name: "USB device".into(),
                code: 43,
            },
        ]),
    }
}

/// A laptop's battery as the card is given it: worn 7.9 %, charging, and
/// what Windows' report adds.
fn battery_seen() -> health_battery::Seen {
    health_battery::Seen {
        batteries: vec![Battery {
            name: "Cell 41".into(),
            maker: "Maker".into(),
            chemistry: Some(Chemistry::LithiumIon),
            in_mwh: true,
            design: 55_237,
            full: 50_867,
            cycles: Some(416),
            now: Some(45_780),
            rate: Some(25_300),
            voltage: Some(17_238),
            power: Power::Charging,
        }],
        report: Some(Report {
            first: Some((
                Day {
                    year: 2022,
                    month: 3,
                    day: 21,
                },
                53_755,
            )),
            life: Some(Life {
                full: Duration::from_secs(6 * 3600 + 5 * 60),
                design: Duration::from_secs(6 * 3600 + 38 * 60),
                until: Day {
                    year: 2025,
                    month: 12,
                    day: 21,
                },
            }),
        }),
    }
}

/// Cleanup's ticks and days as they are at first.
fn first_ticks() {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    s.clean_ticked = None;
    s.clean_download_days = 60;
    vanta_core::settings::persist_settings(&dir, &s).unwrap();
}

impl Lab {
    fn new(drives: Vec<Drive>, trim: bool) -> Lab {
        Lab::cleaning(
            drives,
            trim,
            Cleaned {
                freed: GB + 200 * MB,
                declined: false,
            },
        )
    }

    /// Cleaning answers `answer`.
    fn cleaning(drives: Vec<Drive>, trim: bool, answer: Cleaned) -> Lab {
        first_ticks();
        health::use_fake(Some(Found { drives, trim }));
        health_battery::use_fakes(Some(true), Some(Arc::new(battery_seen)));
        health_heat::use_fake(true);
        let opened: Arc<Mutex<Vec<Tool>>> = Arc::default();
        let o = Arc::clone(&opened);
        health_integrity::use_fakes(
            Some(Arc::new(integrity)),
            Some(Arc::new(move |tool| o.lock().unwrap().push(tool))),
        );
        let links: Arc<Mutex<Vec<String>>> = Arc::default();
        let l = Arc::clone(&links);
        health_drivers::use_fakes(
            Some(Arc::new(drivers)),
            Some(Arc::new(move |link: &str| {
                l.lock().unwrap().push(link.to_owned())
            })),
        );
        // The router answers in 2 ms; the internet in 20, but the 3rd
        // and the 8th of its echoes are lost.
        let pings: Arc<Mutex<Vec<Ipv4Addr>>> = Arc::default();
        let held: Arc<(Mutex<bool>, Condvar)> = Arc::default();
        let (p, h) = (Arc::clone(&pings), Arc::clone(&held));
        health_network::use_fakes(
            Some(Arc::new(network)),
            Some(Arc::new(move |to| {
                drop(h.1.wait_while(h.0.lock().unwrap(), |held| *held).unwrap());
                let mut pings = p.lock().unwrap();
                pings.push(to);
                let nth = pings.iter().filter(|t| **t == to).count();
                if to == ROUTER {
                    Some(2)
                } else {
                    (nth % 5 != 3).then_some(20)
                }
            })),
            Some(Duration::from_millis(250)),
        );
        let (cleaned, measured): (Asked, Arc<Mutex<u32>>) = Default::default();
        let (c, m) = (Arc::clone(&cleaned), Arc::clone(&measured));
        let (freed, memory_read): (Arc<Mutex<u32>>, Arc<Mutex<u32>>) = Default::default();
        let switched: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
        let startup_read: Arc<Mutex<u32>> = Arc::default();
        let switch_answer = Arc::new(Mutex::new(Ok(())));
        let (sw, sr, sa) = (
            Arc::clone(&switched),
            Arc::clone(&startup_read),
            Arc::clone(&switch_answer),
        );
        health_startup::use_fakes(
            Some(Arc::new(move |_px, _light| {
                *sr.lock().unwrap() += 1;
                startup()
            })),
            Some(Arc::new(move |e: &Entry, on| {
                sw.lock().unwrap().push((e.id(), on));
                sa.lock().unwrap().clone()
            })),
        );
        let (f, r) = (Arc::clone(&freed), Arc::clone(&memory_read));
        health_memory::use_fakes(
            Some(Arc::new(move || {
                *r.lock().unwrap() += 1;
                memory()
            })),
            Some(Arc::new(move || {
                *f.lock().unwrap() += 1;
                Trimmed {
                    freed: GB + 200 * MB,
                    processes: 40,
                }
            })),
        );
        health_clean::use_fakes(
            Some(Arc::new(move |_days| {
                *m.lock().unwrap() += 1;
                rows()
            })),
            Some(Arc::new(move |whats: &[What], _days| {
                c.lock().unwrap().push(whats.to_vec());
                answer
            })),
        );
        Lab {
            cleaned,
            measured,
            freed,
            memory_read,
            switched,
            startup_read,
            switch_answer,
            opened,
            links,
            pings,
            held,
        }
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        health::use_fake(None);
        health::use_optimiser(None);
        health::use_carer(None);
        health_clean::use_fakes(None, None);
        health_memory::use_fakes(None, None);
        health_startup::use_fakes(None, None);
        health_battery::use_fakes(None, None);
        health_heat::use_fake(false);
        health_integrity::use_fakes(None, None);
        health_drivers::use_fakes(None, None);
        health_network::use_fakes(None, None, None);
        first_ticks();
    }
}

/// The page in a window of its own, off the screen, once its drives are
/// read.
fn page(ui: &Rc<Ui>, theme: Theme, direction: Direction, first: &str) -> SettingsWindow {
    let s = SettingsWindow::at_scale(
        ui,
        theme,
        direction,
        Some(common::offscreen()),
        Place {
            page: pages::index_of(PAGE).unwrap(),
            collapsed: false,
        },
        health::content(),
        1.0,
    )
    .unwrap();
    s.window().show(false);
    let view = s.view().clone();
    let first = first.to_owned();
    let shown = ui
        .run_until(
            move || {
                view.snapshot()
                    .is_some_and(|snap| snap.elements.iter().any(|e| e.access.name == first))
            },
            Duration::from_secs(10),
        )
        .unwrap();
    assert!(shown, "the drives are shown");
    settle(ui);
    s
}

fn access(s: &SettingsWindow) -> Vec<Access> {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .map(|e| e.access)
        .collect()
}

/// What is named `name`, but a group (each drive's is named after it).
fn find(s: &SettingsWindow, name: &str) -> Option<Access> {
    access(s)
        .into_iter()
        .find(|a| a.name == name && a.role != Role::Group)
}

/// The row named `name`: not a group, nor a heading of the same name.
fn row_named(s: &SettingsWindow, name: &str) -> Access {
    access(s)
        .into_iter()
        .find(|a| a.name == name && !matches!(a.role, Role::Group | Role::Heading))
        .unwrap_or_else(|| panic!("no row {name}"))
}

fn named(s: &SettingsWindow, name: &str) -> bool {
    find(s, name).is_some()
}

/// The description of the element named `name`.
fn said(s: &SettingsWindow, name: &str) -> String {
    find(s, name)
        .unwrap_or_else(|| panic!("nothing named {name}"))
        .description
}

/// `vk` pressed on the window, as a keyboard does.
fn key(s: &SettingsWindow, vk: u16) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
    let hwnd = s.window().hwnd().unwrap();
    // SAFETY: messages to this thread's window.
    unsafe {
        SendMessageW(
            hwnd,
            WM_KEYDOWN,
            Some(WPARAM(usize::from(vk))),
            Some(LPARAM(1)),
        );
        SendMessageW(
            hwnd,
            WM_KEYUP,
            Some(WPARAM(usize::from(vk))),
            Some(LPARAM(0xC000_0001_u32 as isize)),
        );
    }
}

/// Space on the `nth` button named `name`, focused first.
/// The connection test's button: "Run", or "Testing…" while it tests.
fn test_button(s: &SettingsWindow) -> Access {
    access(s)
        .into_iter()
        .find(|a| {
            a.role == Role::Button
                && (a.description.starts_with("Sends 10") || a.description.starts_with("Sending,"))
        })
        .expect("the connection test's button")
}

/// Waits until the connection test's button says `name`: the page is
/// built again a while after what it shows changed.
fn says(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) {
    let said = ui
        .run_until(|| test_button(s).name == name, Duration::from_secs(10))
        .unwrap();
    assert!(said, "{:?}, never {name:?}", test_button(s).name);
    settle(ui);
}

/// The connection test run, as Space on its button.
fn run_test(ui: &Rc<Ui>, s: &SettingsWindow) {
    s.window().focus(Some(test_button(s).node), Some(true));
    settle(ui);
    key(s, VK_SPACE);
    wait(ui, 150);
    settle(ui);
}

fn press(ui: &Rc<Ui>, s: &SettingsWindow, name: &str, nth: usize) {
    let node = access(s)
        .into_iter()
        .filter(|a| a.role == Role::Button && a.name == tr(name))
        .nth(nth)
        .unwrap_or_else(|| panic!("no button {name} #{nth}"))
        .node;
    s.window().focus(Some(node), Some(true));
    settle(ui);
    key(s, VK_SPACE);
    wait(ui, 150);
    settle(ui);
}

/// What each Optimise now button says: its row's caption, then what it
/// does.
fn captions(s: &SettingsWindow) -> Vec<String> {
    access(s)
        .into_iter()
        .filter(|a| a.role == Role::Button && a.name == "Optimise now")
        .map(|a| a.description)
        .collect()
}

#[test]
fn each_drive_shows_its_health_and_verdict() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme(), disk(), usb()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Fast NVMe 512GB");
    // The heads: model, how it is attached, size, the volumes' space.
    assert_eq!(
        said(&s, "Fast NVMe 512GB"),
        "NVMe SSD · 477 GB · C: 16.0 GB free · D: 19.0 GB free"
    );
    assert_eq!(
        said(&s, "Big Disk 2TB"),
        "SATA hard disk · 1.82 TB · E: 700 GB free"
    );
    assert_eq!(said(&s, "Pocket Drive"), "USB drive · 931 GB");
    // The verdicts, read with each drive's head (its badge is not read
    // by itself).
    let verdict = |name: &str| find(&s, name).and_then(|a| a.value);
    assert_eq!(verdict("Fast NVMe 512GB").as_deref(), Some("Good"));
    assert_eq!(verdict("Big Disk 2TB").as_deref(), Some("Watch"));
    assert_eq!(verdict("Pocket Drive"), None);
    assert!(!named(&s, "Good") && !named(&s, "Watch"));
    // Each fact read with its value.
    assert_eq!(
        find(&s, "Temperature now").unwrap().value.as_deref(),
        Some("40°C")
    );
    assert_eq!(
        find(&s, "Hours powered on").unwrap().value.as_deref(),
        Some("565")
    );
    assert_eq!(
        find(&s, "Unsafe shutdowns").unwrap().value.as_deref(),
        Some("120")
    );
    assert!(!named(&s, "40°C"), "the value is not read by itself");
    // The NVMe drive: its life left on a meter, what it counts.
    let life = access(&s)
        .into_iter()
        .find(|a| a.name == "Life left" && a.value.is_some())
        .expect("the life meter");
    assert_eq!(life.value.as_deref(), Some("97%"));
    for name in [
        "Temperature now",
        "Hours powered on",
        "Written in all",
        "Unsafe shutdowns",
        "Read errors",
        "Places replaced",
        "Places waiting",
    ] {
        assert!(named(&s, name), "{name}");
    }
    // The hard disk: why it is watched, in place of a life meter.
    assert_eq!(
        said(&s, "Health"),
        "8 worn places were replaced by spare ones. 2 places could not be read and wait to be replaced."
    );
    // The USB drive: nothing readable, and nothing to optimise.
    assert!(access(&s)
        .iter()
        .any(|a| a.description
            == "This drive tells Windows nothing VANTA can read about its health."));
    let optimise = access(&s)
        .into_iter()
        .filter(|a| a.role == Role::Button && a.name == "Optimise now")
        .count();
    assert_eq!(optimise, 2);
    // TRIM on the SSD; the hard disk is defragmented: the row's caption,
    // read with its button.
    let captions = captions(&s);
    assert!(captions[0].starts_with(
        "TRIM is on: Windows tells the drive which places are free, which keeps it fast. Runs"
    ));
    assert!(captions[1]
        .starts_with("Windows puts the pieces of each file back together, which keeps it fast."));
}

#[test]
fn windows_trim_off_is_said() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Fast NVMe 512GB");
    assert!(
        captions(&s)[0].starts_with("TRIM is off in Windows: the drive slows down as it fills.")
    );
}

#[test]
fn optimise_now_runs_the_optimiser_on_the_drives_volumes() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme(), disk()], true);
    let asked: Arc<Mutex<Vec<Vec<char>>>> = Arc::default();
    let answers = Arc::new(Mutex::new(vec![Optimised::Done, Optimised::Declined]));
    {
        let asked = Arc::clone(&asked);
        let answers = Arc::clone(&answers);
        health::use_optimiser(Some(Arc::new(move |letters: &[char]| {
            asked.lock().unwrap().push(letters.to_vec());
            answers.lock().unwrap().remove(0)
        })));
    }
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Fast NVMe 512GB");
    press(&ui, &s, "Optimise now", 0);
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(*asked.lock().unwrap(), vec![vec!['C', 'D']]);
    assert!(captions(&s)[0].contains("Optimised just now."));
    press(&ui, &s, "Optimise now", 1);
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(asked.lock().unwrap()[1], vec!['E']);
    let c = captions(&s);
    assert!(c[0].contains("Optimised just now."), "the first keeps its");
    assert!(c[1].contains("Not optimised: the administrator prompt was declined."));
}

/// The button "Repair and care" of the SSD, by its words now; and its
/// row's caption, read with it.
fn repair(s: &SettingsWindow) -> Vec<(String, String)> {
    access(s)
        .into_iter()
        .filter(|a| a.role == Role::Button && (a.name == "Repair now" || a.name == "Repairing…"))
        .map(|a| (a.name, a.description))
        .collect()
}

#[test]
fn repair_now_takes_care_of_an_ssd_and_says_what_it_found() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme(), disk(), usb()], false);
    let asked: Arc<Mutex<Vec<Care>>> = Arc::default();
    let answers = Arc::new(Mutex::new(vec![
        Cared::Sound,
        Cared::Mended,
        Cared::AtTheNextStart,
        Cared::Declined,
        Cared::Failed,
    ]));
    {
        let (asked, answers) = (Arc::clone(&asked), Arc::clone(&answers));
        health::use_carer(Some(Arc::new(move |care: &Care| {
            asked.lock().unwrap().push(care.clone());
            answers.lock().unwrap().remove(0)
        })));
    }
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Fast NVMe 512GB");
    // Only the SSD has it, right under its life, and it promises no life
    // back.
    let found = repair(&s);
    assert_eq!(found.len(), 1);
    assert!(found[0].1.contains("Life already used does not come back"));
    let at = |name: &str| access(&s).iter().position(|a| a.name == name).unwrap();
    assert!(at("Life left") < at("Repair now") && at("Repair now") < at("Temperature now"));
    // What the counter gives as hours, at the pace so far.
    let hours = find(&s, "Hours of life left").unwrap();
    assert_eq!(hours.value.as_deref(), Some("13,560"));
    for says in [
        "Done just now: no faults found, and its free places told to it.",
        "Done just now: a fault was found and mended.",
        "A fault was found that Windows mends when it starts next. Restart to finish.",
        "Nothing was done: the administrator prompt was declined.",
        "Windows could not finish it. Try again after a restart.",
    ] {
        press(&ui, &s, "Repair now", 0);
        wait(&ui, 400);
        settle(&ui);
        assert!(repair(&s)[0].1.starts_with(says), "{:?}", repair(&s));
    }
    // TRIM turned on, NTFS alone looked over, every volume optimised.
    let care = Care {
        trim_off: true,
        mend: vec!['C'],
        optimise: vec!['C', 'D'],
    };
    assert_eq!(*asked.lock().unwrap(), vec![care; 5]);
}

/// A drive that does not take TRIM was told nothing of its free places.
#[test]
fn a_drive_without_trim_is_not_said_to_know_its_free_places() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let mut drive = nvme();
    drive.trim = Some(false);
    let _lab = Lab::new(vec![drive], true);
    health::use_carer(Some(Arc::new(|_: &Care| Cared::Sound)));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Fast NVMe 512GB");
    press(&ui, &s, "Repair now", 0);
    wait(&ui, 400);
    settle(&ui);
    let says = "Done just now: no faults found. Mends faults";
    assert!(repair(&s)[0].1.starts_with(says), "{:?}", repair(&s));
}

/// One piece of work at a time on a drive; the page says it takes a
/// while, and the drives are read again after it.
#[test]
fn a_drive_being_repaired_is_not_optimised_meanwhile() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], false);
    let over: Arc<(Mutex<bool>, Condvar)> = Arc::default();
    let o = Arc::clone(&over);
    health::use_carer(Some(Arc::new(move |_: &Care| {
        let long = Duration::from_secs(20);
        drop(o.1.wait_timeout_while(o.0.lock().unwrap(), long, |over| !*over));
        Cared::Sound
    })));
    let optimised: Arc<Mutex<u32>> = Arc::default();
    let n = Arc::clone(&optimised);
    health::use_optimiser(Some(Arc::new(move |_: &[char]| {
        *n.lock().unwrap() += 1;
        Optimised::Done
    })));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Fast NVMe 512GB");
    press(&ui, &s, "Repair now", 0);
    wait(&ui, 400);
    settle(&ui);
    let now = repair(&s);
    assert_eq!(now[0].0, "Repairing…");
    assert!(now[0].1.starts_with("This can take a few minutes"));
    let optimise = access(&s)
        .into_iter()
        .find(|a| a.role == Role::Button && a.name == "Optimise now")
        .unwrap();
    assert!(!optimise.enabled, "not both at once");
    *over.0.lock().unwrap() = true;
    over.1.notify_all();
    wait(&ui, 600);
    settle(&ui);
    assert_eq!(repair(&s)[0].0, "Repair now");
    assert_eq!(*optimised.lock().unwrap(), 0);
}

/// Starting the second drive's freed the first one's button, and the end
/// of one showed the other as done.
#[test]
fn two_drives_are_optimised_side_by_side() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme(), disk()], true);
    let over: Arc<(Mutex<Vec<char>>, Condvar)> = Arc::default();
    let o = Arc::clone(&over);
    health::use_optimiser(Some(Arc::new(move |letters: &[char]| {
        let long = Duration::from_secs(20);
        let waits = |over: &mut Vec<char>| !over.contains(&letters[0]);
        drop(o.1.wait_timeout_while(o.0.lock().unwrap(), long, waits));
        Optimised::Done
    })));
    let end = |letter: char| {
        over.0.lock().unwrap().push(letter);
        over.1.notify_all();
    };
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Fast NVMe 512GB");
    let count = |name: &str| {
        let button = |a: &Access| a.role == Role::Button && a.name == name;
        access(&s).into_iter().filter(button).count()
    };
    press(&ui, &s, "Optimise now", 0);
    wait(&ui, 400);
    press(&ui, &s, "Optimise now", 0);
    wait(&ui, 400);
    assert_eq!((count("Optimising…"), count("Optimise now")), (2, 0));
    end('C');
    wait(&ui, 400);
    settle(&ui);
    assert_eq!((count("Optimising…"), count("Optimise now")), (1, 1));
    assert!(captions(&s)[0].contains("Optimised just now."));
    end('E');
    wait(&ui, 400);
    settle(&ui);
    assert_eq!(count("Optimise now"), 2);
}

/// The tick named `name`, turned over with the keyboard.
fn turn(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) {
    let node = access(s)
        .into_iter()
        .find(|a| a.role == Role::CheckBox && a.name == name)
        .unwrap_or_else(|| panic!("no tick {name}"))
        .node;
    s.window().focus(Some(node), Some(true));
    settle(ui);
    key(s, VK_SPACE);
    wait(ui, 150);
    settle(ui);
}

fn ticked(s: &SettingsWindow, name: &str) -> bool {
    access(s)
        .into_iter()
        .find(|a| a.role == Role::CheckBox && a.name == name)
        .unwrap_or_else(|| panic!("no tick {name}"))
        .checked
        == Some(vanta_ui::widgets::Checked::On)
}

/// The Clean row's caption.
fn head(s: &SettingsWindow) -> String {
    said(s, "Ticked to clean")
}

#[test]
fn cleanup_lists_what_can_go_with_its_size() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Ticked to clean");
    // A row each, as Windows 11's Temporary files page has them, the
    // browser by its name.
    for name in [
        "Temporary files",
        "Windows' temporary files",
        "Windows Update files",
        "Delivery Optimisation files",
        "Thumbnails",
        "Crash dumps and error reports",
        "Shader caches",
        "Microsoft Edge cache",
        "Replay leftovers",
        "Recycle Bin",
        "Old downloads",
        "Previous Windows installation",
    ] {
        assert!(
            access(&s)
                .iter()
                .any(|a| a.role == Role::CheckBox && a.name == name),
            "{name}"
        );
    }
    // Ticked at first as Windows ticks them.
    for (name, on) in [
        ("Temporary files", true),
        ("Windows' temporary files", false),
        ("Thumbnails", true),
        ("Microsoft Edge cache", false),
        ("Recycle Bin", false),
        ("Old downloads", false),
        ("Previous Windows installation", false),
    ] {
        assert_eq!(ticked(&s, name), on, "{name}");
    }
    // Each tick says what it holds and how much; what goes for good and
    // what Windows asks rights for say so.
    let tick = |name: &str| {
        access(&s)
            .into_iter()
            .find(|a| a.role == Role::CheckBox && a.name == name)
            .unwrap()
            .description
    };
    assert_eq!(
        tick("Temporary files"),
        "Files programs left in your temporary folder, untouched for a week. 1.50 MB"
    );
    assert!(tick("Recycle Bin")
        .contains("Emptied for good: nothing in it can be brought back. 2.00 GB"));
    assert!(tick("Old downloads").contains("Deleted for good: it does not go to the Recycle Bin."));
    assert!(tick("Previous Windows installation")
        .contains("Windows asks for administrator rights. 12.0 GB"));
    assert!(
        !tick("Windows' temporary files").contains(" MB"),
        "no size it cannot see"
    );
    // The ticked rows' total, and Clean.
    let total = 3 * MB / 2 + 900 * MB + 40 * MB + 3 * MB + 250 * MB;
    assert_eq!(
        head(&s),
        format!(
            "{} in the ticked rows. Windows asks for administrator rights once, for what is its own.",
            health_clean::bytes(total)
        )
    );
    assert!(access(&s)
        .iter()
        .any(|a| a.role == Role::Button && a.name == "Clean" && a.enabled));
    // The downloads' days, Storage Sense's choices.
    assert!(named(&s, "Downloads go after"));
}

#[test]
fn clean_cleans_the_ticked_rows_and_says_what_was_freed() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Ticked to clean");
    // The Recycle Bin ticked, Thumbnails not: kept, and in what is asked.
    turn(&ui, &s, "Recycle Bin");
    turn(&ui, &s, "Thumbnails");
    assert!(ticked(&s, "Recycle Bin") && !ticked(&s, "Thumbnails"));
    let dir = vanta_core::paths::data_dir().unwrap();
    let kept = vanta_core::settings::load_settings(&dir)
        .clean_ticked
        .unwrap();
    assert!(kept.contains(&"recycle-bin".to_owned()) && !kept.contains(&"thumbnails".to_owned()));
    let before = *lab.measured.lock().unwrap();
    press(&ui, &s, "Clean", 0);
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(
        *lab.cleaned.lock().unwrap(),
        vec![vec![
            What::Temp,
            What::UpdateCache,
            What::DeliveryOptimisation,
            What::CrashDumps,
            What::ShaderCaches,
            What::Replay,
            What::RecycleBin,
        ]]
    );
    assert!(
        head(&s).ends_with("Freed 1.20 GB just now."),
        "{}",
        head(&s)
    );
    assert!(*lab.measured.lock().unwrap() > before, "measured again");
    // What cannot be brought back is said with Clean.
    assert!(
        head(&s).contains("Gone for good, with no way back: Recycle Bin."),
        "{}",
        head(&s)
    );
    turn(&ui, &s, "Old downloads");
    assert!(head(&s).contains("Gone for good, with no way back: Recycle Bin, Old downloads."));
}

/// The page left and seen again while a card is still read waits for that
/// read (each visit began another, and the memory grew with them); a card
/// that changed meanwhile is read once more after it.
#[test]
fn a_card_is_read_once_at_a_time() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(vec![nvme()], true);
    // A slow disk: each measuring waits for its turn.
    let (begun, gate) = (
        Arc::new(Mutex::new(0)),
        Arc::new((Mutex::new(0), Condvar::new())),
    );
    let (b, g) = (Arc::clone(&begun), Arc::clone(&gate));
    health_clean::use_fakes(
        Some(Arc::new(move |_days| {
            let nth = {
                let mut begun = b.lock().unwrap();
                *begun += 1;
                *begun
            };
            let (over, told) = &*g;
            let wait = Duration::from_secs(20);
            drop(told.wait_timeout_while(over.lock().unwrap(), wait, |n| *n < nth));
            rows()
        })),
        Some(Arc::new(|_: &[What], _| Cleaned {
            freed: GB,
            declined: false,
        })),
    );
    let let_through = |n: i32| {
        *gate.0.lock().unwrap() = n;
        gate.1.notify_all();
    };
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Fast NVMe 512GB");
    let quick = *lab.memory_read.lock().unwrap();
    for _ in 0..3 {
        health::set_seen(false);
        health::set_seen(true);
        wait(&ui, 100);
    }
    assert_eq!(*begun.lock().unwrap(), 1, "one read, whatever was seen");
    // The cards that were done are read at each visit.
    assert_eq!(*lab.memory_read.lock().unwrap(), quick + 3);
    let_through(1);
    wait(&ui, 400);
    settle(&ui);
    assert!(named(&s, "Ticked to clean"));

    // Seen again, it reads again; cleaned meanwhile, once more after.
    health::set_seen(false);
    health::set_seen(true);
    wait(&ui, 100);
    assert_eq!(*begun.lock().unwrap(), 2);
    press(&ui, &s, "Clean", 0);
    wait(&ui, 300);
    assert_eq!(*begun.lock().unwrap(), 2);
    let_through(3);
    wait(&ui, 400);
    settle(&ui);
    assert_eq!(*begun.lock().unwrap(), 3, "read again after the cleaning");
}

/// "Downloads go after" changed while the page measured: the size stayed
/// the old days' and Clean deleted by the new ones.
#[test]
fn new_days_are_measured_before_clean_deletes_by_them() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    let asked: Arc<Mutex<Vec<u16>>> = Arc::default();
    let gate = Arc::new((Mutex::new(1), Condvar::new()));
    let (a, g) = (Arc::clone(&asked), Arc::clone(&gate));
    health_clean::use_fakes(
        Some(Arc::new(move |days| {
            let nth = {
                let mut asked = a.lock().unwrap();
                asked.push(days);
                asked.len()
            };
            let (over, told) = &*g;
            let long = Duration::from_secs(20);
            drop(told.wait_timeout_while(over.lock().unwrap(), long, |n| *n < nth));
            rows()
        })),
        Some(Arc::new(|_: &[What], _| Cleaned {
            freed: GB,
            declined: false,
        })),
    );
    let let_through = |n: usize| {
        *gate.0.lock().unwrap() = n;
        gate.1.notify_all();
    };
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Ticked to clean");
    turn(&ui, &s, "Old downloads");
    wait(&ui, 400);
    let clean_on = |s: &SettingsWindow| {
        let clean = |a: &Access| a.role == Role::Button && a.name == "Clean";
        access(s).into_iter().find(clean).unwrap().enabled
    };
    assert!(clean_on(&s));
    // Seen again: it measures, and meanwhile the days are changed.
    health::set_seen(false);
    health::set_seen(true);
    wait(&ui, 100);
    let days = access(&s)
        .into_iter()
        .find(|a| a.role == Role::ComboBox && a.name == "Downloads go after")
        .unwrap()
        .node;
    s.window().focus(Some(days), Some(true));
    settle(&ui);
    key(&s, 0x26); // Up: 30 days.
    wait(&ui, 400);
    settle(&ui);
    assert_eq!(*asked.lock().unwrap(), [60, 60]);
    assert!(!clean_on(&s), "its size is not known yet");
    let_through(2);
    wait(&ui, 400);
    settle(&ui);
    assert_eq!(*asked.lock().unwrap(), [60, 60, 30], "measured once more");
    assert!(!clean_on(&s), "the size shown is the old days'");
    let_through(3);
    wait(&ui, 400);
    settle(&ui);
    assert!(clean_on(&s));
}

/// The page is built again a moment after a tick: Clean pressed before
/// that must not empty the bin that was just unticked.
#[test]
fn clean_leaves_what_was_unticked_a_moment_ago() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Ticked to clean");
    turn(&ui, &s, "Recycle Bin");
    wait(&ui, 400);
    settle(&ui);
    let of = |role: Role, name: &str| {
        access(&s)
            .into_iter()
            .find(|a| a.role == role && a.name == name)
            .unwrap()
            .node
    };
    let (tick, clean) = (of(Role::CheckBox, "Recycle Bin"), of(Role::Button, "Clean"));
    s.window().focus(Some(tick), Some(true));
    key(&s, VK_SPACE);
    s.window().focus(Some(clean), Some(true));
    key(&s, VK_SPACE);
    wait(&ui, 400);
    settle(&ui);
    let cleaned = lab.cleaned.lock().unwrap();
    assert_eq!(cleaned.len(), 1);
    assert!(cleaned[0].contains(&What::Temp));
    assert!(!cleaned[0].contains(&What::RecycleBin), "{cleaned:?}");
}

/// "Freed 1.20 GB just now." stood there for days.
#[test]
fn just_now_is_said_until_the_page_is_left() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    health::use_optimiser(Some(Arc::new(|_: &[char]| Optimised::Done)));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Ticked to clean");
    for name in ["Clean", "Free memory", "Optimise now"] {
        press(&ui, &s, name, 0);
        wait(&ui, 400);
        settle(&ui);
    }
    let said = || {
        let now = access(&s).into_iter();
        now.filter(|a| a.role == Role::Button && a.description.contains("just now."))
            .count()
    };
    assert_eq!(said(), 3);
    health::set_seen(false);
    health::set_seen(true);
    wait(&ui, 600);
    settle(&ui);
    assert_eq!(said(), 0);
}

#[test]
fn own_buttons_clean_their_row_alone() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Ticked to clean");
    press(&ui, &s, "Empty Recycle Bin", 0);
    wait(&ui, 300);
    settle(&ui);
    press(&ui, &s, "Delete temporary files", 0);
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(
        *lab.cleaned.lock().unwrap(),
        vec![vec![What::RecycleBin], vec![What::Temp]]
    );
}

#[test]
fn a_declined_prompt_is_said() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::cleaning(
        vec![nvme()],
        true,
        Cleaned {
            freed: 3 * MB,
            declined: true,
        },
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Ticked to clean");
    press(&ui, &s, "Clean", 0);
    wait(&ui, 300);
    settle(&ui);
    assert!(head(&s).ends_with(
        "Freed 3.00 MB just now. The administrator prompt was declined: Windows' own files stayed."
    ));
}

#[test]
fn memory_says_what_is_in_use_and_what_holds_it() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Free memory");
    let b = health_clean::bytes;
    // Each read as one: its title, its value, its caption.
    let in_use = find(&s, "In use").unwrap();
    assert_eq!(in_use.value.as_deref(), Some("63%"));
    assert_eq!(
        in_use.description,
        format!(
            "{} of {} in use; {} available.",
            b(10 * GB),
            b(16 * GB),
            b(6 * GB)
        )
    );
    assert_eq!(find(&s, "Standby").unwrap().value, Some(b(4 * GB)));
    assert_eq!(
        find(&s, "Committed").unwrap().value,
        Some(format!("{} of {}", b(14 * GB), b(32 * GB)))
    );
    let page_file = find(&s, "Page file").unwrap();
    assert_eq!(page_file.value, Some(b(16 * GB)));
    assert_eq!(
        page_file.description,
        "On C:. 9% of it in use now, 77% at most since Windows started. Windows sets its size."
    );
    // The programs holding the most, each with all its processes.
    let brave = find(&s, "Brave Browser").unwrap();
    assert_eq!(brave.value, Some(b(600 * MB)));
    assert_eq!(brave.description, "3 processes");
    assert_eq!(
        find(&s, "Antimalware Service Executable")
            .unwrap()
            .description,
        ""
    );
    assert!(!named(&s, &b(600 * MB)), "the value is not read by itself");
}

#[test]
fn free_memory_asks_the_programs_and_says_what_came_back() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Free memory");
    let read = *lab.memory_read.lock().unwrap();
    press(&ui, &s, "Free memory", 0);
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(*lab.freed.lock().unwrap(), 1);
    assert!(*lab.memory_read.lock().unwrap() > read, "read again");
    let said = access(&s)
        .into_iter()
        .find(|a| a.role == Role::Button && a.name == "Free memory")
        .unwrap()
        .description;
    assert!(
        said.ends_with(&format!(
            "Programs gave back {} just now.",
            health_clean::bytes(GB + 200 * MB)
        )),
        "{said}"
    );
}

/// The switch named `name`, turned with the keyboard.
fn flip(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) {
    let node = access(s)
        .into_iter()
        .find(|a| a.role == Role::Switch && a.name == name)
        .unwrap_or_else(|| panic!("no switch {name}"))
        .node;
    s.window().focus(Some(node), Some(true));
    settle(ui);
    key(s, VK_SPACE);
    wait(ui, 300);
    settle(ui);
}

fn switch(s: &SettingsWindow, name: &str) -> Access {
    access(s)
        .into_iter()
        .find(|a| a.role == Role::Switch && a.name == name)
        .unwrap_or_else(|| panic!("no switch {name}"))
}

#[test]
fn startup_lists_what_starts_with_windows_and_its_impact() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Vendor Agent");
    let head = find(&s, "Start with Windows now").unwrap();
    assert_eq!(head.value.as_deref(), Some("3 of 4"));
    assert!(head
        .description
        .starts_with("The impact is what each program used"));
    // Each with its maker, impact and what it used; on or off as Windows
    // says.
    let chat = switch(&s, "Chat");
    assert_eq!(chat.checked, Some(vanta_ui::widgets::Checked::On));
    assert_eq!(
        chat.description,
        format!(
            "Chat Inc · High impact · 2.4 s of processor time and {} read and written at the last sign-in",
            health_clean::bytes(40 * MB)
        )
    );
    let tool = switch(&s, "Tool");
    assert_eq!(tool.checked, Some(vanta_ui::widgets::Checked::Off));
    assert_eq!(
        tool.description, "No impact. Windows asks for administrator rights.",
        "off: no impact; every user's asks for rights"
    );
    assert_eq!(
        switch(&s, "Vendor Updater").description,
        format!(
            "Vendor · Low impact · 0.1 s of processor time and {} read and written at the last sign-in. Windows asks for administrator rights.",
            health_clean::bytes(50 * 1024)
        )
    );
    assert_eq!(
        switch(&s, "Vendor Agent").description,
        "Vendor · Medium impact · 0.5 s of processor time at the last sign-in. Windows asks for administrator rights."
    );
    // Apps, then tasks, then services, each group with what it holds.
    for title in ["Tasks at sign-in", "Services"] {
        assert!(named(&s, title), "{title}");
    }
}

#[test]
fn a_switch_goes_to_windows_and_a_declined_prompt_is_said() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Vendor Agent");
    let read = *lab.startup_read.lock().unwrap();
    flip(&ui, &s, "Chat");
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(
        *lab.switched.lock().unwrap(),
        vec![("user-run:Chat".to_owned(), false)]
    );
    assert!(*lab.startup_read.lock().unwrap() > read, "read again");
    *lab.switch_answer.lock().unwrap() = Err(vanta::elevated::DECLINED.to_owned());
    flip(&ui, &s, "Vendor Agent");
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(
        lab.switched.lock().unwrap().last(),
        Some(&("service:agent".to_owned(), false))
    );
    let head = find(&s, "Start with Windows now").unwrap().description;
    assert!(
        head.ends_with("The administrator prompt was declined: Vendor Agent did not change."),
        "{head}"
    );
}

#[test]
fn no_drive_is_said() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(Vec::new(), true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "No drive to show");
    assert!(!named(&s, "Optimise now"));
}

#[test]
fn the_battery_says_its_wear_cycles_and_windows_report() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Charge cycles");
    assert_eq!(said(&s, "Cell 41"), "Maker · Lithium-ion · 17.2 V");
    // Each read as one: its title, its value, its caption.
    let capacity = find(&s, "Capacity").unwrap();
    assert_eq!(capacity.value.as_deref(), Some("92.1%"));
    assert_eq!(
        capacity.description,
        "Holds 50.9 Wh when full, of 55.2 Wh when new: it has worn 7.9%."
    );
    assert_eq!(
        find(&s, "Charge cycles").unwrap().value.as_deref(),
        Some("416")
    );
    let charge = find(&s, "Charge").unwrap();
    assert_eq!(charge.value.as_deref(), Some("90%"));
    assert_eq!(charge.description, "Charging at 25.3 W.");
    let life = find(&s, "Battery life").unwrap();
    assert_eq!(life.value.as_deref(), Some("6 h 05 min"));
    assert_eq!(
        life.description,
        "On a full charge, as Windows measured it up to 21 December 2025; 6 h 38 min when it was new."
    );
    let first = find(&s, "First recorded capacity").unwrap();
    assert_eq!(first.value.as_deref(), Some("53.8 Wh"));
    assert!(first.description.contains("March 2022"));
    assert!(!named(&s, "416"), "the value is not read by itself");
}

#[test]
fn several_batteries_are_told_apart() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    health_battery::use_fakes(
        Some(true),
        Some(Arc::new(|| {
            let mut seen = battery_seen();
            let mut second = seen.batteries[0].clone();
            second.name = "Cell 42".into();
            seen.batteries.push(second);
            seen
        })),
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Cell 42");
    let groups: Vec<String> = access(&s)
        .into_iter()
        .filter(|a| a.role == Role::Group && a.name.starts_with("Battery"))
        .map(|a| a.name)
        .collect();
    assert_eq!(groups, ["Battery 1", "Battery 2"]);
    assert!(named(&s, "Cell 41"));
}

#[test]
fn no_battery_no_card() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    health_battery::use_fakes(Some(false), None);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Free memory");
    assert!(!named(&s, "Battery"));
    assert!(!named(&s, "Charge cycles"));
    assert!(named(&s, "Temperatures & fans"));
}

/// A reading of the temperatures, given to the card as the sensor bus
/// would, and the page shown again.
fn heat(ui: &Rc<Ui>, h: Heat) {
    health_heat::take(h);
    // The page is made again a quarter of a second after the last time.
    wait(ui, 350);
    settle(ui);
}

#[test]
fn temperatures_show_each_reading_its_highest_and_whether_slowed() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        "Reading the temperatures…",
    );
    let warm = Heat {
        cpu: Some(62.0),
        gpu: Some(55.0),
        zone: Some(54.0),
        fan: Some(41.0),
        cpu_hot: Some(false),
        gpu_hot: Some(false),
        zone_limit: Some(100.0),
    };
    heat(
        &ui,
        Heat {
            cpu: Some(78.0),
            ..warm
        },
    );
    heat(&ui, warm);
    assert!(!named(&s, "Reading the temperatures…"));
    let cpu = find(&s, "Processor").unwrap();
    assert_eq!(cpu.value.as_deref(), Some("62°C"));
    assert_eq!(cpu.description, "Highest 78°C while this page was open.");
    assert_eq!(
        find(&s, "Graphics card").unwrap().value.as_deref(),
        Some("55°C")
    );
    assert!(said(&s, "Thermal zone").starts_with("As the computer's firmware reads it."));
    assert_eq!(
        find(&s, "Graphics card fan").unwrap().value.as_deref(),
        Some("41%")
    );
    let flag = find(&s, "Slowed for heat").unwrap();
    assert_eq!(flag.value.as_deref(), Some("No"));
    assert!(!named(&s, "62°C"), "the value is not read by itself");
    // The session's line, a value a second.
    assert_eq!(health_heat::session().lines.len(), 3);
    // Slowed for heat now, then earlier.
    heat(
        &ui,
        Heat {
            cpu_hot: Some(true),
            ..warm
        },
    );
    let flag = find(&s, "Slowed for heat").unwrap();
    assert_eq!(flag.value.as_deref(), Some("Now"));
    assert_eq!(flag.description, "The processor slows itself to cool down.");
    heat(&ui, warm);
    let flag = find(&s, "Slowed for heat").unwrap();
    assert_eq!(flag.value.as_deref(), Some("Earlier"));
    assert!(flag.description.starts_with("For 1 s in all"));
}

#[test]
fn without_its_driver_the_processor_says_what_reads_it() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        "Reading the temperatures…",
    );
    heat(
        &ui,
        Heat {
            zone: Some(48.0),
            zone_limit: Some(100.0),
            ..Heat::default()
        },
    );
    assert!(said(&s, "Processor").contains("PawnIO"));
    // It leads to the switch in General.
    assert_eq!(find(&s, "Processor").unwrap().role, Role::Button);
    assert!(said(&s, "Fans").starts_with("Only an NVIDIA graphics card's fan"));
    assert_eq!(
        find(&s, "Thermal zone").unwrap().value.as_deref(),
        Some("48°C")
    );
}

#[test]
fn the_temperatures_are_read_only_while_the_page_is_seen() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    // The sensor bus itself this time.
    health_heat::use_fake(false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Free memory");
    assert!(health_heat::watching(), "seen: read once a second");
    health::set_seen(false);
    assert!(!health_heat::watching(), "not seen: nothing read");
    drop(s);
}

#[test]
fn system_integrity_says_windows_state_in_plain_words() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Up time");
    assert!(named(&s, "System integrity"));
    assert_eq!(
        said(&s, "Windows 11 Pro"),
        "Version 26H2 · OS build 26300.7462"
    );
    let updates = find(&s, "Updates").unwrap();
    assert_eq!(updates.value.as_deref(), Some("1 waiting"));
    assert!(
        updates
            .description
            .starts_with("Windows Update last checked: Today, "),
        "{}",
        updates.description
    );
    // Each update its own row, in its own language.
    assert_eq!(
        said(&s, "2026-12 Cumulative Update for Windows 11 (KB5070001)"),
        "Waiting to install."
    );
    assert_eq!(
        said(&s, "Maker - Extension - 1.2.3"),
        "Optional: Settings lists it under Optional updates."
    );
    let restart = find(&s, "Restart").unwrap();
    assert_eq!(restart.value.as_deref(), Some("Needed"));
    assert_eq!(
        restart.description,
        "Windows Update installed updates that a restart completes. Files to replace or delete at the next restart: 3."
    );
    let up = find(&s, "Up time").unwrap();
    assert_eq!(up.value.as_deref(), Some("2 days 8 h"));
    assert!(up
        .description
        .contains("Last turned on with fast startup: Today, "));
    let drives = find(&s, "Drive errors").unwrap();
    assert_eq!(drives.value.as_deref(), Some("2"));
    assert!(drives
        .description
        .starts_with("Reads or writes tried again: 2. Last: Today, "));
    assert_eq!(
        find(&s, "Hardware errors").unwrap().value.as_deref(),
        Some("1")
    );
    assert_eq!(
        find(&s, "Devices with a problem").unwrap().value.as_deref(),
        Some("2")
    );
    assert_eq!(
        said(&s, "USB device"),
        "Code 43: Windows stopped it because it reported problems."
    );
    assert_eq!(
        said(&s, "Fingerprint sensor"),
        "Code 28: Its driver is not installed."
    );
    let groups: Vec<String> = access(&s)
        .into_iter()
        .filter(|a| a.role == Role::Group)
        .map(|a| a.name)
        .filter(|n| n.starts_with("Windows") || n.starts_with("Errors") || n == "Devices")
        .collect();
    assert_eq!(
        groups,
        [
            "Windows",
            "Errors in the last 30 days",
            "Devices",
            "Windows' repair tools"
        ]
    );
}

#[test]
fn windows_own_tools_are_opened_not_run_here() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Up time");
    press(&ui, &s, "Windows Update", 0);
    press(&ui, &s, "Device Manager", 0);
    press(&ui, &s, "Run", 0);
    press(&ui, &s, "Run", 1);
    press(&ui, &s, "Open", 0);
    assert_eq!(
        *lab.opened.lock().unwrap(),
        [
            Tool::WindowsUpdate,
            Tool::DeviceManager,
            Tool::RepairImage,
            Tool::CheckFiles,
            Tool::MemoryTest
        ]
    );
    // Each button says what it opens and that Windows asks for rights.
    let run = access(&s)
        .into_iter()
        .find(|a| a.role == Role::Button && a.name == "Run")
        .unwrap();
    assert!(run.description.ends_with(
        "Windows asks for administrator rights. Opens DISM /RestoreHealth in a console."
    ));
}

#[test]
fn a_healthy_windows_says_so() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    health_integrity::use_fakes(
        Some(Arc::new(|| Integrity {
            updates: Some(Updates::default()),
            errors: Some(Errors {
                log_from: Some(now() - 10 * 86_400),
                ..Errors::default()
            }),
            devices: Some(Vec::new()),
            ..integrity()
        })),
        None,
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Up time");
    let updates = find(&s, "Updates").unwrap();
    assert_eq!(updates.value.as_deref(), Some("Up to date"));
    assert_eq!(updates.description, "Windows Update has not checked yet.");
    let drives = find(&s, "Drive errors").unwrap();
    assert_eq!(drives.value.as_deref(), Some("None"));
    assert!(drives.description.starts_with(
        "None logged by the drives' drivers or the file system. Windows' log goes back to "
    ));
    assert_eq!(
        said(&s, "Devices with a problem"),
        "Every device Device Manager lists works."
    );
    assert!(!named(&s, "USB device"));
}

#[test]
fn what_cannot_be_read_and_long_lists_are_said() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    health_integrity::use_fakes(
        Some(Arc::new(|| Integrity {
            updates: None,
            restart: vec![Restart::Files(11)],
            devices: Some(
                (1..=7)
                    .map(|n| Problem {
                        name: if n == 1 {
                            String::new()
                        } else {
                            format!("Device {n}")
                        },
                        code: 22,
                    })
                    .collect(),
            ),
            ..integrity()
        })),
        None,
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Up time");
    let updates = find(&s, "Updates").unwrap();
    assert_eq!(updates.value.as_deref(), Some("Unknown"));
    assert_eq!(updates.description, "Windows Update did not answer.");
    assert!(named(&s, "Windows Update"), "its button still opens it");
    // Files alone: Windows does not ask for a restart.
    let restart = find(&s, "Restart").unwrap();
    assert_eq!(restart.value.as_deref(), Some("Not needed"));
    assert_eq!(
        restart.description,
        "Windows does not ask for one. Files to replace or delete at the next restart: 11."
    );
    // Seven devices: five named here, all in Device Manager; one with no
    // name as Device Manager calls it.
    assert_eq!(
        said(&s, "Devices with a problem"),
        "As Device Manager marks them; the first 5 here, all of them there."
    );
    assert_eq!(
        said(&s, "Unknown device"),
        "Code 22: It is turned off in Device Manager."
    );
    assert!(named(&s, "Device 5"));
    assert!(!named(&s, "Device 6"));
}

#[test]
fn an_unread_device_list_is_not_said_to_be_fine() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    health_integrity::use_fakes(
        Some(Arc::new(|| Integrity {
            devices: None,
            ..integrity()
        })),
        None,
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Up time");
    let devices = find(&s, "Devices with a problem").unwrap();
    assert_eq!(devices.value.as_deref(), Some("Unknown"));
    assert_eq!(
        devices.description,
        "Device Manager's list could not be read."
    );
}

#[test]
fn gpu_and_drivers_say_each_driver_and_check_opens_its_maker_s_page() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Intel chipset");
    assert!(named(&s, "GPU & drivers"));
    // A graphics card's driver by its version, NVIDIA's as NVIDIA's site
    // numbers it; the others by their dates.
    let card = find(&s, "NVIDIA Card 9000").unwrap();
    assert_eq!(card.value.as_deref(), Some("560.94"));
    assert_eq!(
        card.description,
        "Dated 14 August 2024; Device Manager calls it version 32.0.15.6094."
    );
    let intel = find(&s, "Intel Graphics 770").unwrap();
    assert_eq!(intel.value.as_deref(), Some("31.0.101.5333"));
    assert_eq!(intel.description, "Dated 7 February 2024, from Intel.");
    assert_eq!(
        find(&s, "Realtek Audio").unwrap().value.as_deref(),
        Some("30 June 2023")
    );
    assert_eq!(
        said(&s, "Realtek Audio"),
        "Version 6.0.9549.1 from Realtek."
    );
    assert_eq!(
        said(&s, "Intel Ethernet I225-V"),
        "Version 1.1.3.28 from Intel."
    );
    // The chipset: one row a maker, its newest driver; Windows' own left
    // out.
    let chipset = find(&s, "Intel chipset").unwrap();
    assert_eq!(chipset.value.as_deref(), Some("8 February 2024"));
    assert_eq!(
        chipset.description,
        "Drivers on 3 devices; the newest is version 2406.5.5.0."
    );
    assert!(!named(&s, "PCI standard host bridge"));
    // Check: the maker's page, or Windows Update for any other.
    for nth in 0..5 {
        press(&ui, &s, "Check", nth);
    }
    assert_eq!(
        *lab.links.lock().unwrap(),
        [
            health_drivers::page("Intel"),
            health_drivers::page("NVIDIA"),
            OPTIONAL_UPDATES,
            health_drivers::page("Intel"),
            health_drivers::page("Intel"),
        ]
    );
    let check = access(&s)
        .into_iter()
        .filter(|a| a.role == Role::Button && a.name == "Check")
        .nth(1)
        .unwrap();
    assert_eq!(
        check.description,
        "Dated 14 August 2024; Device Manager calls it version 32.0.15.6094. Opens NVIDIA's driver page."
    );
}

#[test]
fn intel_s_1968_date_and_windows_own_drivers_are_explained() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    health_drivers::use_fakes(
        Some(Arc::new(|| {
            drivers()
                .into_iter()
                .filter(|d| d.kind != Kind::Chipset || d.version == "10.1.27.2")
                .chain([Driver {
                    kind: Kind::Sound,
                    device: "USB Audio Device".into(),
                    provider: "Microsoft".into(),
                    version: "10.0.26100.1".into(),
                    date: Some(day(2006, 6, 21)),
                }])
                .collect()
        })),
        None,
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Intel chipset");
    let chipset = find(&s, "Intel chipset").unwrap();
    assert_eq!(chipset.value.as_deref(), Some("18 July 1968"));
    assert_eq!(
        chipset.description,
        "Drivers on 2 devices; the newest is version 10.1.27.2. Intel dates these files 18 July 1968 on purpose, so that Windows prefers any newer driver."
    );
    let usb = find(&s, "USB Audio Device").unwrap();
    assert_eq!(usb.value.as_deref(), Some("With Windows"));
    assert_eq!(usb.description, "Comes with Windows: version 10.0.26100.1.");
}

#[test]
fn windows_own_chipset_drivers_alone_are_said() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    health_drivers::use_fakes(
        Some(Arc::new(|| {
            drivers()
                .into_iter()
                .filter(|d| d.kind != Kind::Chipset || d.provider == "Microsoft")
                .collect()
        })),
        None,
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Realtek Audio");
    let chipset = row_named(&s, "Chipset");
    assert_eq!(chipset.value.as_deref(), Some("With Windows"));
    assert_eq!(chipset.description, "Windows' own driver on 1 device.");
}

#[test]
fn no_driver_read_is_said() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(vec![nvme()], true);
    health_drivers::use_fakes(Some(Arc::new(Vec::new)), None);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "No driver to show");
    assert_eq!(
        said(&s, "No driver to show"),
        "Windows lets VANTA read none of this computer's drivers."
    );
}

/// Waits for the connection's test to end and the page to show it.
fn tested(ui: &Rc<Ui>) {
    let done = ui
        .run_until(
            || health_network::last_test().is_some_and(|r| !r.running()),
            Duration::from_secs(10),
        )
        .unwrap();
    assert!(done, "the test ends");
    wait(ui, 150);
    settle(ui);
}

#[test]
fn the_network_says_its_adapters_and_tests_the_connection_when_asked() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(vec![nvme()], true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Latency and loss");
    let wifi = find(&s, "Wi-Fi").unwrap();
    assert_eq!(wifi.value.as_deref(), Some("866.7 Mbps"));
    assert_eq!(
        wifi.description,
        "Maker Wi-Fi 6 card; the internet goes through it."
    );
    let ethernet = find(&s, "Ethernet").unwrap();
    assert_eq!(ethernet.value.as_deref(), Some("2.5 Gbps"));
    assert_eq!(ethernet.description, "Maker 2.5G Ethernet");
    // Nothing goes out when the page opens; what will be tested is said.
    let router = find(&s, "Router (192.168.1.1)").unwrap();
    assert_eq!(router.value, None);
    assert_eq!(router.description, "Not tested yet.");
    assert_eq!(said(&s, "Internet (1.1.1.1)"), "Not tested yet.");
    assert!(lab.pings.lock().unwrap().is_empty());
    // The row's button says what it does.
    let button = test_button(&s);
    assert_eq!(button.name, "Run");
    assert_eq!(
        button.description,
        "Sends 10 small packets, one a second, to the router and to 1.1.1.1 (Cloudflare)."
    );
    *lab.held.0.lock().unwrap() = true;
    run_test(&ui, &s);
    says(&ui, &s, "Testing…");
    let testing = test_button(&s);
    assert!(!testing.enabled, "one test at a time");
    assert_eq!(said(&s, "Router (192.168.1.1)"), "Waiting for the answers…");
    *lab.held.0.lock().unwrap() = false;
    lab.held.1.notify_all();
    tested(&ui);
    says(&ui, &s, "Run");
    let router = find(&s, "Router (192.168.1.1)").unwrap();
    assert_eq!(router.value.as_deref(), Some("2 ms"));
    assert_eq!(router.description, "Average of 10 answers; none lost.");
    let internet = find(&s, "Internet (1.1.1.1)").unwrap();
    assert_eq!(internet.value.as_deref(), Some("20 ms"));
    assert_eq!(
        internet.description,
        "Average of 8 answers; 2 of 10 lost (20%)."
    );
    let pings = lab.pings.lock().unwrap().clone();
    assert_eq!(pings.iter().filter(|t| **t == ROUTER).count(), 10);
    assert_eq!(
        pings
            .iter()
            .filter(|t| **t == Ipv4Addr::new(1, 1, 1, 1))
            .count(),
        10
    );
    assert_eq!(test_button(&s).name, "Run", "it can test again");
}

#[test]
fn no_adapter_no_router_and_no_answer_are_said() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(vec![nvme()], true);
    let p = Arc::clone(&lab.pings);
    health_network::use_fakes(
        Some(Arc::new(Network::default)),
        Some(Arc::new(move |to| {
            p.lock().unwrap().push(to);
            None
        })),
        Some(Duration::from_millis(10)),
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Latency and loss");
    assert_eq!(
        said(&s, "Not connected"),
        "No network adapter is connected."
    );
    run_test(&ui, &s);
    tested(&ui);
    let router = row_named(&s, "Router");
    assert_eq!(router.value.as_deref(), Some("None"));
    assert_eq!(
        router.description,
        "The internet's route names no router to send to."
    );
    let internet = find(&s, "Internet (1.1.1.1)").unwrap();
    assert_eq!(internet.value.as_deref(), Some("No answer"));
    assert_eq!(internet.description, "None of the 10 came back.");
    assert_eq!(*lab.pings.lock().unwrap(), [Ipv4Addr::new(1, 1, 1, 1); 10]);
}

/// Where `node` is in the window, from its top.
fn top_of(s: &SettingsWindow, node: vanta_ui::layout::NodeId) -> f32 {
    s.view().with_tree(|t| t.absolute(node).y).unwrap()
}

#[test]
fn the_score_names_the_three_worst_and_each_leads_to_its_card() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let _lab = Lab::new(vec![nvme(), disk(), usb()], true);
    let s = page(&ui, Theme::Dark, Direction::Ltr, "Fast NVMe 512GB");
    assert!(named(&s, "Working out the score…") || named(&s, "Needs care"));
    settle_score(&ui, &s);
    // The disk to watch 20; D: nearly full, a corrected hardware error 10
    // each; two devices 10; what is left 5 or less each.
    let ring = find(&s, "Health score").expect("the ring");
    assert_eq!(ring.role, Role::ProgressBar);
    let read = Read::now().expect("every card has read");
    let score = read.score(now());
    assert_eq!(
        ring.value.as_deref(),
        Some(score.score.to_string().as_str())
    );
    assert_eq!(ring.description, "of 100");
    let rows: Vec<(String, String)> = access(&s)
        .into_iter()
        .filter(|a| a.description.starts_with("Takes "))
        .map(|a| (a.name, a.description))
        .collect();
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(
        rows[0],
        (
            "Keep an eye on Big Disk 2TB".to_owned(),
            "Takes 20 points off · Drives".to_owned()
        )
    );
    assert!(rows.iter().any(|r| r.0 == "Drive D: is nearly full"));
    // One of them leads to its card: its heading comes into view.
    let (name, says) = rows
        .iter()
        .find(|r| r.1.ends_with("System integrity"))
        .expect("one of Windows' own")
        .clone();
    let heading = access(&s)
        .into_iter()
        .find(|a| a.name == "System integrity" && a.role == Role::Heading)
        .unwrap()
        .node;
    let height = s.window().size().1;
    assert!(top_of(&s, heading) > height, "far below at first");
    let row = access(&s)
        .into_iter()
        .find(|a| a.name == name && a.description == says)
        .unwrap();
    s.window().focus(Some(row.node), Some(true));
    settle(&ui);
    key(&s, VK_SPACE);
    wait(&ui, 700);
    settle(&ui);
    let at = top_of(&s, heading);
    assert!((0.0..height / 2.0).contains(&at), "in view: {at}");
}

/// Waits until every card has read, and so the score is known.
fn settle_score(ui: &Rc<Ui>, s: &SettingsWindow) {
    let view = s.view().clone();
    let known = ui
        .run_until(
            move || {
                view.snapshot().is_some_and(|snap| {
                    snap.elements.iter().any(|e| {
                        e.access.name == "Health score" && e.access.value.as_deref() != Some("–")
                    })
                })
            },
            Duration::from_secs(10),
        )
        .unwrap();
    assert!(known, "the score is known");
    settle(ui);
}

#[test]
fn a_computer_with_nothing_wrong_scores_100_and_heat_takes_its_points() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let _lab = Lab::new(vec![], true);
    health_battery::use_fakes(Some(false), None);
    health_integrity::use_fakes(Some(Arc::new(Integrity::default)), None);
    health_startup::use_fakes(
        Some(Arc::new(|_, _| health_startup::Found::default())),
        None,
    );
    let s = page(&ui, Theme::Light, Direction::Ltr, "No drive to show");
    settle_score(&ui, &s);
    let score = |s: &SettingsWindow| find(s, "Health score").unwrap().value.unwrap();
    assert_eq!(score(&s), "100");
    assert!(named(&s, "Good") && named(&s, "Nothing here needs you."));
    assert!(!access(&s)
        .iter()
        .any(|a| a.description.starts_with("Takes ")));
    let hot = |on: bool| Heat {
        cpu: Some(97.0),
        cpu_hot: Some(on),
        ..Heat::default()
    };
    heat(&ui, hot(true));
    assert_eq!(score(&s), "85");
    assert_eq!(
        said(&s, "Slowed for heat in the last minute"),
        "Takes 15 points off · Temperatures & fans"
    );
    // Not slowed the next second: the score stays for its minute.
    heat(&ui, hot(false));
    assert_eq!(score(&s), "85");
}

#[test]
fn the_weekly_check_is_off_until_turned_on_and_alerts_only_when_something_fails() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let stored = || {
        let dir = vanta_core::paths::data_dir().unwrap();
        vanta_core::settings::load_settings(&dir)
    };
    let set = |change: &dyn Fn(&mut vanta_core::settings::Settings)| {
        let dir = vanta_core::paths::data_dir().unwrap();
        let mut s = vanta_core::settings::load_settings(&dir);
        change(&mut s);
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
    };
    set(&|s| {
        s.health_weekly = false;
        s.notifications = true;
        s.quiet_hours = false;
    });
    let _lab = Lab::new(vec![nvme()], true);
    {
        let s = page(&ui, Theme::Dark, Direction::Ltr, "Fast NVMe 512GB");
        settle_score(&ui, &s);
        assert!(switch(&s, "Check every week").checked == Some(vanta_ui::widgets::Checked::Off));
        flip(&ui, &s, "Check every week");
        assert!(stored().health_weekly, "saved");
    }
    // On: it waits, a week away.
    health_weekly::follow(|| {});
    assert!(health_weekly::waiting());
    let failing = |verdict: fn() -> Drive| {
        health_weekly::use_fake(Some(Arc::new(move || health_weekly::Seen {
            drives: vec![verdict()],
            errors: Errors::default(),
        })));
        health_weekly::check()
    };
    alert_watch::use_fake(Some(alert_watch::Fake::default()));
    let shown = |ui: &Rc<Ui>| {
        let theirs = Rc::clone(ui);
        health_weekly::arrived(&move || Ok(Rc::clone(&theirs))).unwrap()
    };
    // A disk to watch is not failing: nothing is said.
    assert!(!failing(disk));
    assert!(!shown(&ui) && !toasts::showing());
    // One that says it is failing is said, once.
    assert!(failing(dying));
    assert!(shown(&ui) && toasts::showing());
    assert!(!shown(&ui), "said once");
    toasts::let_go();
    // Kept quiet by set hours with critical alerts kept quiet too: tried
    // again later, not lost.
    set(&|s| {
        s.quiet_hours = true;
        s.quiet_from = 0;
        s.quiet_to = 1439;
        s.quiet_but_critical = false;
    });
    assert!(failing(dying));
    assert!(!shown(&ui) && !toasts::showing());
    // Off: no wait, and nothing said.
    set(&|s| {
        s.quiet_hours = false;
        s.quiet_but_critical = true;
        s.health_weekly = false;
    });
    health_weekly::follow(|| {});
    assert!(!health_weekly::waiting());
    assert!(failing(dying));
    assert!(!shown(&ui) && !toasts::showing());
    health_weekly::use_fake(None);
    alert_watch::use_fake(None);
}

/// A drive that warns it is failing.
fn dying() -> Drive {
    let mut log = [0u8; 512];
    log[0] = 0x04;
    log[3] = 100;
    log[4] = 10;
    Drive {
        health: Some(NvmeLog::parse(&log).unwrap().health()),
        ..nvme()
    }
}

/// What a row says is read whole in both languages, however long.
#[test]
fn no_caption_is_cut() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    for (language, direction) in [("en", Direction::Ltr), ("ar", Direction::Rtl)] {
        vanta::i18n::set_language(language);
        let _lab = Lab::new(vec![nvme(), disk(), usb()], true);
        let s = page(&ui, Theme::Dark, direction, "Fast NVMe 512GB");
        shot_heat(&ui);
        let at = pages::index_of(PAGE).unwrap();
        let cut = common::cut_texts(&ui, || s.frame(at).unwrap().scroll().clone());
        drop(s);
        assert!(cut.is_empty(), "{language}: {cut:#?}");
    }
    vanta::i18n::set_language("en");
}

/// The report of what the cards read, in both languages: a file of each
/// format, all of it on one page.
#[test]
fn the_report_is_one_page_in_both_languages() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let personal = vanta::report::Personal::from_vars(|_| None);
    let when = chrono::Local::now();
    let out = std::env::var_os("VANTA_SHOTS").map(PathBuf::from);
    for (lang, direction) in [("en", Direction::Ltr), ("ar", Direction::Rtl)] {
        vanta::i18n::set_language(lang);
        let _lab = Lab::new(vec![nvme(), disk(), usb()], true);
        let s = page(&ui, Theme::Light, direction, "Fast NVMe 512GB");
        shot_heat(&ui);
        let read = Read::now().expect("every card has read");
        drop(s);
        let sheet = health_report::sheet(&read, &read.score(now()), when, &personal);
        assert!(health_report::fits(&sheet, direction == Direction::Rtl).unwrap());
        for (format, starts, name) in [
            (Format::Pdf, &b"%PDF-1.4"[..], "pdf"),
            (Format::Png, &b"\x89PNG"[..], "png"),
            (Format::Json, &b"{"[..], "json"),
        ] {
            let file = health_report::bytes(format, &read, when, &personal).unwrap();
            assert!(file.starts_with(starts));
            if let Some(out) = &out {
                std::fs::write(out.join(format!("report-{lang}.{name}")), file).unwrap();
            }
        }
    }
    vanta::i18n::set_language("en");
}

#[test]
#[ignore = "pictures for the design review: VANTA_SHOTS=<folder>"]
fn health_shots() {
    let _only = common::exclusive();
    let Some(out) = std::env::var_os("VANTA_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let ui = Ui::new().unwrap();
    for (lang, direction) in [("en", Direction::Ltr), ("ar", Direction::Rtl)] {
        vanta::i18n::set_language(lang);
        for theme in [Theme::Dark, Theme::Light] {
            let look = if theme == Theme::Dark {
                "dark"
            } else {
                "light"
            };
            let _lab = Lab::new(vec![nvme(), disk(), usb()], true);
            let s = page(&ui, theme, direction, "Fast NVMe 512GB");
            shot_heat(&ui);
            health_network::test();
            tested(&ui);
            let shot = |name: &str| {
                wait(&ui, 300);
                settle(&ui);
                let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
                std::fs::write(
                    out.join(format!("health-{name}-{lang}-{look}.bmp")),
                    image.bmp(),
                )
                .unwrap();
            };
            shot("page");
            // The first screens only, when that is all that changed.
            let few = std::env::var_os("VANTA_SHOTS_FEW").is_some();
            for part in [
                "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
                "17", "18", "19", "20", "21", "22", "23",
            ]
            .into_iter()
            .take(if few { 1 } else { usize::MAX })
            {
                wheel(&s, -900);
                shot(part);
            }
            drop(s);
        }
    }
}

/// The README's picture of the page, on a made-up PC at ease.
#[test]
#[ignore = "the README's picture: VANTA_SHOTS=<folder>"]
fn readme_picture() {
    let _only = common::exclusive();
    let out = PathBuf::from(std::env::var_os("VANTA_SHOTS").expect("VANTA_SHOTS names a folder"));
    let ui = Ui::new().unwrap();
    vanta::i18n::set_language("en");
    let mut fast = nvme();
    for (v, free) in fast.volumes.iter_mut().zip([54, 171]) {
        (v.free, v.ntfs) = (free * GB, true);
    }
    let _lab = Lab::new(vec![fast], true);
    let calm = || Integrity {
        errors: None,
        devices: Some(Vec::new()),
        ..integrity()
    };
    health_integrity::use_fakes(Some(Arc::new(calm)), None);
    let s = SettingsWindow::at_scale(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place {
            page: pages::index_of(PAGE).unwrap(),
            collapsed: false,
        },
        health::content(),
        1.25,
    )
    .unwrap();
    s.window().show(false);
    shot_heat(&ui);
    wait(&ui, 2500);
    settle(&ui);
    let image = common::capture(s.window().hwnd().unwrap(), true).unwrap();
    std::fs::write(out.join("health.bmp"), image.bmp()).unwrap();
}

/// This computer's own score, beside what Windows says of it: how long the
/// page takes to have it, and what takes the points (no names).
#[test]
#[ignore = "reads this computer: figures only, run by hand"]
fn this_computers_score() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let started = std::time::Instant::now();
    let s = SettingsWindow::at_scale(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place {
            page: pages::index_of(PAGE).unwrap(),
            collapsed: false,
        },
        health::content(),
        1.0,
    )
    .unwrap();
    s.window().show(false);
    let read = ui
        .run_until(|| Read::now().is_some(), Duration::from_secs(120))
        .unwrap();
    assert!(read, "every card has read");
    println!("read in {:.1} s", started.elapsed().as_secs_f64());
    let read = Read::now().unwrap();
    let personal = vanta::report::Personal::from_env();
    let when = chrono::Local::now();
    let j = health_report::json(&read, &read.score(now()), when, &personal);
    println!("score {} ({})", j["score"]["value"], j["score"]["standing"]);
    for f in j["score"]["points_off"].as_array().unwrap() {
        println!("  {} {}", f["points"], f["what"]);
    }
    println!("errors {}", j["errors_last_30_days"]);
    println!("device problem codes {}", j["device_problem_codes"]);
    println!("restart needed {}", j["restart_needed"]);
    let made = std::time::Instant::now();
    let page = health_report::bytes(Format::Pdf, &read, when, &personal).unwrap();
    println!(
        "the page as PDF: {} KB in {:.1} s",
        page.len() / 1024,
        made.elapsed().as_secs_f64()
    );
    let sheet = health_report::sheet(&read, &read.score(now()), when, &personal);
    assert!(health_report::fits(&sheet, false).unwrap());
}

/// Two minutes of the page open, for the pictures: the processor warms
/// under a load and cools, the card stays calm.
/// The temperatures of a computer whose processor's are not read.
#[test]
#[ignore = "pictures for the design review: VANTA_SHOTS=<folder>"]
fn health_driver_shots() {
    let _only = common::exclusive();
    let Some(out) = std::env::var_os("VANTA_SHOTS").map(PathBuf::from) else {
        return;
    };
    let ui = Ui::new().unwrap();
    for (lang, direction) in [("en", Direction::Ltr), ("ar", Direction::Rtl)] {
        vanta::i18n::set_language(lang);
        for (theme, look) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            let _lab = Lab::new(vec![nvme()], true);
            let s = page(
                &ui,
                theme,
                direction,
                vanta::i18n::tr("Reading the temperatures…"),
            );
            heat(
                &ui,
                Heat {
                    zone: Some(48.0),
                    zone_limit: Some(100.0),
                    ..Heat::default()
                },
            );
            let row = find(&s, vanta::i18n::tr("Processor")).unwrap().node;
            s.window().focus(Some(row), Some(true));
            wait(&ui, 300);
            settle(&ui);
            let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
            std::fs::write(out.join(format!("health-{lang}-{look}.bmp")), image.bmp()).unwrap();
        }
    }
    vanta::i18n::set_language("en");
}

fn shot_heat(ui: &Rc<Ui>) {
    for i in 0..120u32 {
        let t = f64::from(i);
        let load = if (30..70).contains(&i) { 18.0 } else { 0.0 };
        health_heat::take(Heat {
            cpu: Some(52.0 + load + (t * 0.7).sin() * 2.0),
            gpu: Some(47.0 + (t * 0.3).sin()),
            zone: Some(50.0 + load * 0.6),
            fan: Some(38.0 + load),
            cpu_hot: Some(false),
            gpu_hot: Some(false),
            zone_limit: Some(100.0),
        });
    }
    wait(ui, 100);
    settle(ui);
}

/// The wheel turned by `delta` over the page.
fn wheel(s: &SettingsWindow, delta: i16) {
    use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_MOUSEWHEEL};
    let (w, h) = s.window().size();
    let scale = s.window().scale();
    let hwnd = s.window().hwnd().unwrap();
    let mut p = POINT {
        x: (w * 0.6 * scale) as i32,
        y: (h * 0.7 * scale) as i32,
    };
    // SAFETY: a point of this thread's window to the screen's; a message
    // to the window.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut p);
        SendMessageW(
            hwnd,
            WM_MOUSEWHEEL,
            Some(WPARAM((delta as u16 as usize) << 16)),
            Some(LPARAM(
                ((p.y as u16 as isize) << 16) | (p.x as u16 as isize),
            )),
        );
    }
}
