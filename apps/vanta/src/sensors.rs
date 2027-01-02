//! What the computer is doing, read once a second while something shows it
//! (`01` §5: sensor sampling is one of the three timers, and runs only
//! while something displays it).
//!
//! [`watch`] hands each [`Reading`] to `f`, on a thread of its own: one at
//! once, then one a second. Every watcher shares that thread; it starts with
//! the first and ends when the last [`Watch`] is dropped, so nothing reads
//! while nothing shows a reading. A watcher says what it needs
//! ([`Needs`], [`watch_with`]): what none needs is not read (the overlay
//! reads no processes; the Overview no temperatures). One that nobody looks
//! at may be read less often ([`watch_every`]: the alerts' watch).
//!
//! The readings are Windows' own, as Task Manager reads them: the
//! processors' busy time (`GetSystemTimes`), memory in use
//! (`GlobalMemoryStatusEx`: all of it but what is available), the graphics
//! card's usage (its busiest engine, from the `GPU Engine` counters Task
//! Manager reads; the card is the one Windows calls high-performance), the
//! busiest processes (one `NtQuerySystemInformation`), the fixed drives
//! (`GetDiskFreeSpaceEx`), the network adapter of the default route
//! (`GetIfEntry2`) and the time since Windows started. A game's frame rate
//! comes from the VANTA frame-rate service (`vanta-fps`); a game is a
//! program drawing frames whose window covers its screen (`01` §5's game
//! mode), not VANTA itself.
//!
//! The hardware's own readings ([`Hardware`]), for those that need them:
//! the processor's temperature and power through the PawnIO driver, which
//! the same service reads (`vanta_fps::processor`), while the user lets it
//! be used ([`use_driver`]); the NVIDIA card's through its driver's library
//! (`vanta_core::nvml`), the battery and the thermal zones from Windows
//! (`vanta_health::thermal`).
//!
//! `#![allow(unsafe_code)]`: Win32 calls with no safe wrapper; each says
//! why it is sound.
#![allow(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How often a reading comes.
pub const EVERY: Duration = Duration::from_secs(1);
/// How many of the busiest processes a reading names.
pub const PROCESSES: usize = 5;
/// A program drew its last frame at most this long ago to count as drawing
/// (the service's events come in buffers flushed once a second).
const DRAWING_MS: u64 = 2_500;

/// Memory, bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub used: u64,
    pub total: u64,
}

/// The graphics card Windows calls high-performance (the one games use).
#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub name: String,
    /// Its busiest engine's usage, %; none when Windows gives no counters.
    pub load: Option<f64>,
    /// The card (`(HighPart, LowPart)` of its LUID), for [`engine_times`].
    pub luid: crate::gpu_process::Luid,
    /// Each engine's usage, %, in Windows' order of the card's engines;
    /// empty when the load is unknown.
    pub engines: Vec<f64>,
}

/// The game being played, as far as the readings tell.
#[derive(Clone, Debug, PartialEq)]
pub enum Game {
    /// The frame-rate service does not run: frame rates are unknown.
    Unknown,
    /// No program draws frames over a whole screen.
    None,
    /// A program draws frames over a whole screen.
    Playing {
        name: String,
        fps: f64,
        /// The time between its frames over the last second, ms.
        frame_ms: f64,
        /// Their standard deviation, ms.
        frame_sd: f64,
        /// The rate its slowest 1 % of frames of the last 10 s ran at.
        low: f64,
        pid: u32,
        /// Its program, when Windows lets it be read.
        exe: Option<PathBuf>,
        /// How its frames reach the screen (only while a watcher needs
        /// [`Needs::modes`]).
        mode: vanta_fps::PresentMode,
    },
}

impl Game {
    /// A game known by its name and rate only (tests, previews).
    pub fn playing(name: &str, fps: f64) -> Self {
        Game::Playing {
            name: name.to_string(),
            fps,
            frame_ms: if fps > 0.0 { 1_000.0 / fps } else { 0.0 },
            frame_sd: 0.0,
            low: 0.0,
            pid: 0,
            exe: None,
            mode: vanta_fps::PresentMode::Unknown,
        }
    }
}

/// What a watcher needs read: what no watcher needs is not read (each
/// reading costs, and some wake the thread more than once).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// The processors' share in use.
    pub cpu: bool,
    /// The memory in use.
    pub memory: bool,
    /// The graphics card's load.
    pub gpu: bool,
    /// The network's rates.
    pub network: bool,
    /// The game and its frames (the frame-rate service measures while
    /// any watcher needs them).
    pub frames: bool,
    /// The game's present mode as well (the self-test, diagnostics).
    pub modes: bool,
    /// The busiest processes.
    pub processes: bool,
    /// The fixed drives.
    pub drives: bool,
    /// Which of [`Hardware`]'s readings.
    pub hardware: Sensors,
}

/// Which of the hardware's own readings a watcher needs: each costs, the
/// graphics card's most (`vanta_core::nvml::Wanted`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sensors {
    /// The processor's temperature and power (the PawnIO driver).
    pub cpu: bool,
    /// What is asked of the graphics card (NVML).
    pub gpu: vanta_core::nvml::Wanted,
    pub battery: bool,
    /// Windows' thermal zones (`vanta_health::thermal`): the firmware's
    /// own temperatures, and whether they slow the processors.
    pub zones: bool,
}

impl Sensors {
    pub fn any(self) -> bool {
        self.cpu || self.gpu.any() || self.battery || self.zones
    }

    fn or(self, other: Sensors) -> Sensors {
        let (a, b) = (self.gpu, other.gpu);
        Sensors {
            cpu: self.cpu || other.cpu,
            gpu: vanta_core::nvml::Wanted {
                load: a.load || b.load,
                temp: a.temp || b.temp,
                clocks: a.clocks || b.clocks,
                power: a.power || b.power,
                fan: a.fan || b.fan,
                memory: a.memory || b.memory,
                slowdown: a.slowdown || b.slowdown,
            },
            battery: self.battery || other.battery,
            zones: self.zones || other.zones,
        }
    }
}

impl Needs {
    /// The Overview's.
    pub const OVERVIEW: Needs = Needs {
        cpu: true,
        memory: true,
        gpu: true,
        network: true,
        frames: true,
        modes: false,
        processes: true,
        drives: true,
        hardware: Sensors {
            cpu: false,
            gpu: vanta_core::nvml::Wanted {
                load: false,
                temp: false,
                clocks: false,
                power: false,
                fan: false,
                memory: false,
                slowdown: false,
            },
            battery: false,
            zones: false,
        },
    };

    fn or(self, other: Needs) -> Needs {
        Needs {
            cpu: self.cpu || other.cpu,
            memory: self.memory || other.memory,
            gpu: self.gpu || other.gpu,
            network: self.network || other.network,
            frames: self.frames || other.frames,
            modes: self.modes || other.modes,
            processes: self.processes || other.processes,
            drives: self.drives || other.drives,
            hardware: self.hardware.or(other.hardware),
        }
    }
}

/// The hardware's own readings; each none where this PC gives none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hardware {
    /// The processor's package, °C (the PawnIO driver).
    pub cpu_temp: Option<f64>,
    /// W (the PawnIO driver).
    pub cpu_power: Option<f64>,
    /// The NVIDIA card's, °C.
    pub gpu_temp: Option<f64>,
    /// W.
    pub gpu_power: Option<f64>,
    /// Its memory in use, %.
    pub vram: Option<f64>,
    /// The battery's charge, %, and whether it charges.
    pub battery: Option<(u8, bool)>,
    /// Whether the processor slows itself for heat now (Intel's package
    /// thermal status, through the PawnIO driver).
    pub cpu_hot: Option<bool>,
    /// The NVIDIA card's fan, % of its top speed.
    pub gpu_fan: Option<f64>,
    /// Whether heat holds the NVIDIA card's clocks back now.
    pub gpu_hot: Option<bool>,
    /// The hottest of Windows' thermal zones, °C.
    pub zone_temp: Option<f64>,
    /// The most a thermal zone holds back what it cools: the lowest
    /// passive limit, % (100: not at all).
    pub zone_limit: Option<f64>,
}

/// One of the busiest processes.
#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub pid: u32,
    /// Its program's own name (its file description), or its file's.
    pub name: String,
    /// Its program, when Windows lets it be read.
    pub exe: Option<PathBuf>,
    /// Share of all the processors, %.
    pub cpu: f64,
    /// What it alone holds in RAM, bytes: Task Manager's figure.
    pub memory: u64,
}

/// A fixed drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// "C:".
    pub letter: String,
    /// Its volume's label; empty when it has none.
    pub label: String,
    pub used: u64,
    pub total: u64,
}

/// The network adapter of the default route.
#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    /// Its name in Windows ("Wi-Fi", "Ethernet").
    pub name: String,
    /// Bits a second.
    pub receive: f64,
    pub send: f64,
}

/// What does not change while Windows runs, read once per watch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct System {
    /// "Windows 11 Home".
    pub windows: String,
    /// "25H2"; empty on a Windows that has none.
    pub version: String,
    /// "26300.7462".
    pub build: String,
    /// The processor's name, as Windows gives it.
    pub processor: String,
    /// Memory installed, bytes.
    pub installed: u64,
    /// The motherboard's maker and model, as the firmware gives them;
    /// empty when it gives none.
    pub board: String,
    /// Every graphics card, as DXGI names them.
    pub graphics: Vec<String>,
}

/// One reading of everything (see the module).
#[derive(Clone, Debug)]
pub struct Reading {
    /// Share of all the processors busy, %; none on the first reading.
    pub cpu: Option<f64>,
    pub memory: Memory,
    pub gpu: Option<Gpu>,
    pub game: Game,
    /// The busiest first.
    pub processes: Vec<Process>,
    pub drives: Vec<Drive>,
    /// None when there is no default route (offline).
    pub network: Option<Network>,
    /// Since Windows started.
    pub up: Duration,
    pub system: Arc<System>,
    /// None unless a watcher needs it.
    pub hardware: Option<Hardware>,
}

/// Whether the PawnIO driver may be used (General's "Processor temperature
/// and power", `07` P8).
static DRIVER: AtomicBool = AtomicBool::new(false);

/// From the next reading on, the processor's temperature and power are
/// asked for (`on`), or not at all.
pub fn use_driver(on: bool) {
    DRIVER.store(on, Ordering::Relaxed);
}

/// Whether they are asked for.
pub fn driver_used() -> bool {
    DRIVER.load(Ordering::Relaxed)
}

type Watcher = Box<dyn Fn(&Reading) + Send + Sync>;

/// One that watches: what it needs, and how often.
#[derive(Clone)]
struct Watching {
    id: u64,
    needs: Needs,
    every: Duration,
    hands: Arc<Watcher>,
}

#[derive(Default)]
struct Hub {
    next: u64,
    watchers: Vec<Watching>,
    running: bool,
}

/// The shared thread's state and its wake-up.
struct Shared {
    hub: Mutex<Hub>,
    wake: Condvar,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| Shared {
        hub: Mutex::new(Hub::default()),
        wake: Condvar::new(),
    })
}

/// Readings go to the watcher while this lives.
#[must_use = "the readings stop when the watch is dropped"]
pub struct Watch(u64);

impl Drop for Watch {
    fn drop(&mut self) {
        let s = shared();
        if let Ok(mut hub) = s.hub.lock() {
            hub.watchers.retain(|w| w.id != self.0);
        }
        s.wake.notify_all();
    }
}

/// Hands every reading to `f`, on the readings' thread, until the
/// [`Watch`] is dropped: what the Overview needs ([`Needs::OVERVIEW`]).
pub fn watch(f: impl Fn(&Reading) + Send + Sync + 'static) -> Watch {
    watch_with(Needs::OVERVIEW, f)
}

/// As [`watch`], reading what `needs` asks.
pub fn watch_with(needs: Needs, f: impl Fn(&Reading) + Send + Sync + 'static) -> Watch {
    watch_every(needs, EVERY, f)
}

/// As [`watch_with`], a reading each `every` (a second at least).
pub fn watch_every(
    needs: Needs,
    every: Duration,
    f: impl Fn(&Reading) + Send + Sync + 'static,
) -> Watch {
    let s = shared();
    let mut hub = s.hub.lock().unwrap_or_else(|e| e.into_inner());
    let id = hub.next;
    hub.next += 1;
    hub.watchers.push(Watching {
        id,
        needs,
        every: every.max(EVERY),
        hands: Arc::new(Box::new(f)),
    });
    if !hub.running {
        hub.running = true;
        let started = std::thread::Builder::new()
            .name("sensors".into())
            .spawn(run);
        if started.is_err() {
            hub.running = false;
        }
    }
    s.wake.notify_all();
    Watch(id)
}

/// Whether the readings' thread runs (for tests: it ends with the last
/// watch).
pub fn running() -> bool {
    shared().hub.lock().map(|h| h.running).unwrap_or(false)
}

/// What all of `watchers` need.
fn union(watchers: &[Watching]) -> Needs {
    watchers
        .iter()
        .fold(Needs::default(), |all, w| all.or(w.needs))
}

/// The readings' thread: a reading, then a wait, while anyone watches.
fn run() {
    let s = shared();
    let mut readers = Readers::new();
    // When each watcher's next reading is: none yet for one that has come.
    let mut due: HashMap<u64, Instant> = HashMap::new();
    loop {
        let start = Instant::now();
        let (watchers, kept): (Vec<Watching>, Needs) = {
            let mut hub = s.hub.lock().unwrap_or_else(|e| e.into_inner());
            if hub.watchers.is_empty() {
                hub.running = false;
                return;
            }
            // Those due before the next second come along: one waking for
            // all.
            let near = start + EVERY.mul_f64(0.95);
            let waits = |w: &&Watching| due.get(&w.id).is_none_or(|t| *t <= near);
            (
                hub.watchers.iter().filter(waits).cloned().collect(),
                union(&hub.watchers),
            )
        };
        if !watchers.is_empty() {
            let reading = readers.read(union(&watchers), kept);
            for w in &watchers {
                due.insert(w.id, start + w.every);
                (w.hands)(&reading);
            }
        }
        // Until the next one is due, or until a watcher comes or goes: one
        // that comes gets a reading at once.
        let mut hub = s.hub.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let next = hub.watchers.iter().map(|w| due.get(&w.id).copied()).min();
            // None: nobody watches, or somebody has just come.
            let Some(Some(next)) = next else {
                break;
            };
            let Some(left) = next.checked_duration_since(Instant::now()) else {
                break;
            };
            hub = match s.wake.wait_timeout(hub, left) {
                Ok((h, _)) => h,
                Err(e) => e.into_inner().0,
            };
        }
        due.retain(|id, _| hub.watchers.iter().any(|w| w.id == *id));
    }
}

/// Everything a reading needs between two readings.
struct Readers {
    system: Arc<System>,
    cpu: Option<(u64, u64)>,
    processes: vanta_core::process_list::ProcessReader,
    usage: vanta_core::process_list::UsageTracker,
    logical: usize,
    /// Each process's program, when Windows lets it be read.
    /// Keyed by number and start time: a number is reused.
    programs: HashMap<(u32, i64), Option<PathBuf>>,
    /// Programs' own names (their file descriptions, or their files').
    names: HashMap<PathBuf, String>,
    /// The game playing, and its name.
    playing: Option<(PathBuf, String)>,
    /// The process that was the game at the last reading.
    played: Option<u32>,
    gpu: Option<(crate::gpu_process::Luid, String)>,
    /// How many engines (nodes) the card has.
    nodes: u32,
    /// Readings of the card that gave nothing, one after another, and when
    /// it was last looked for: its driver put in anew gives it another
    /// number.
    silent: u32,
    found: Instant,
    /// The card's engines' running times at the last reading, and when.
    engines: Option<(Vec<i64>, Instant)>,
    frames: vanta_fps::Reader,
    labels: HashMap<String, String>,
    net: Option<(u32, u64, u64, Instant)>,
    /// The busiest apps of the last reading, in order (their rows' numbers).
    shown: Vec<u32>,
    /// The service's readings of the processor, while they are asked for.
    processor: Option<vanta_fps::processor::Reader>,
    /// Opened the first time hardware readings are needed (none: this PC
    /// has none).
    nvml: Option<Option<vanta_core::nvml::Nvml>>,
    zones: Option<Option<vanta_health::thermal::Zones>>,
}

/// How many readings of the card in a row give nothing before it is looked
/// for again, and how often at most.
const SILENT: u32 = 3;
const LOOK_FOR_IT: Duration = Duration::from_secs(60);

/// The card its readings are of.
fn the_card(
    adapters: &[(crate::gpu_process::Luid, String)],
) -> Option<(crate::gpu_process::Luid, String)> {
    win::high_performance().or_else(|| adapters.first().cloned())
}

/// Whether the card is to be looked for again, after `silent` readings that
/// gave nothing, so long after the last look.
fn look_for_it(silent: u32, since: Duration) -> bool {
    silent >= SILENT && since >= LOOK_FOR_IT
}

impl Readers {
    fn new() -> Self {
        let adapters = win::adapters();
        let gpu = the_card(&adapters);
        let mut system = win::system();
        system.graphics = adapters.into_iter().map(|a| a.1).collect();
        let nodes = gpu
            .as_ref()
            .and_then(|(luid, _)| win::engine_count(*luid))
            .unwrap_or(0);
        Self {
            system: Arc::new(system),
            // The first reading's share is over the time the readers took
            // to start.
            cpu: win::cpu_times(),
            processes: vanta_core::process_list::ProcessReader::default(),
            usage: vanta_core::process_list::UsageTracker::default(),
            logical: std::thread::available_parallelism().map_or(1, |n| n.get()),
            programs: HashMap::new(),
            names: HashMap::new(),
            playing: None,
            played: None,
            // As the processors': the first reading has a share.
            engines: gpu
                .as_ref()
                .and_then(|(luid, _)| win::engine_times(*luid, nodes))
                .map(|t| (t, Instant::now())),
            gpu,
            nodes,
            silent: 0,
            found: Instant::now(),
            frames: vanta_fps::Reader::new(),
            labels: HashMap::new(),
            net: None,
            shown: Vec::new(),
            processor: None,
            nvml: None,
            zones: None,
        }
    }

    /// A reading of the card gave something, or nothing.
    fn heard_of_card(&mut self, something: bool) {
        self.silent = if something {
            0
        } else {
            self.silent.saturating_add(1)
        };
        if look_for_it(self.silent, self.found.elapsed()) {
            self.silent = 0;
            self.found = Instant::now();
            self.gpu = the_card(&win::adapters());
            self.nodes = self
                .gpu
                .as_ref()
                .and_then(|(luid, _)| win::engine_count(*luid))
                .unwrap_or(0);
            self.engines = None;
            if matches!(self.nvml, Some(Some(_))) {
                self.nvml = None;
            }
        }
    }

    /// Reads what `needs` asks; `kept` is what anyone who watches needs,
    /// now or at another time.
    fn read(&mut self, needs: Needs, kept: Needs) -> Reading {
        // A share is between two readings: one that nobody takes any more
        // starts again.
        if !kept.cpu {
            self.cpu = None;
        }
        if !kept.gpu {
            self.engines = None;
        }
        if !kept.network {
            self.net = None;
        }
        let cpu = needs.cpu.then(win::cpu_times).flatten().and_then(|now| {
            let before = self.cpu.replace(now)?;
            busy_share(before, now)
        });
        let gpu = needs
            .gpu
            .then(|| self.gpu.clone())
            .flatten()
            .map(|(luid, name)| {
                let now = win::engine_times(luid, self.nodes).map(|t| (t, Instant::now()));
                self.heard_of_card(now.is_some());
                let before = std::mem::replace(&mut self.engines, now.clone());
                let shares = match (before, now) {
                    (Some((a, at)), Some((b, bt))) => {
                        engine_shares(&a, &b, bt.saturating_duration_since(at))
                    }
                    _ => None,
                };
                Gpu {
                    name,
                    load: shares.as_deref().map(busiest_share),
                    luid,
                    engines: shares.unwrap_or_default(),
                }
            });
        Reading {
            cpu,
            memory: if needs.memory {
                win::memory()
            } else {
                Memory::default()
            },
            gpu,
            game: if needs.frames {
                self.game(needs.modes)
            } else {
                Game::Unknown
            },
            processes: if needs.processes {
                self.processes()
            } else {
                Vec::new()
            },
            drives: if needs.drives {
                self.drives()
            } else {
                Vec::new()
            },
            network: if needs.network { self.network() } else { None },
            up: win::up(),
            system: Arc::clone(&self.system),
            hardware: needs
                .hardware
                .any()
                .then(|| self.hardware(needs.hardware, kept.hardware)),
        }
    }

    fn hardware(&mut self, wanted: Sensors, kept: Sensors) -> Hardware {
        if !(kept.cpu && driver_used()) {
            self.processor = None;
        }
        let cpu = if wanted.cpu && driver_used() {
            self.processor.get_or_insert_default().read()
        } else {
            Default::default()
        };
        let gpu = if wanted.gpu.any() {
            self.nvml
                .get_or_insert_with(vanta_core::nvml::Nvml::load)
                .as_ref()
                .and_then(|n| n.read_only(wanted.gpu))
        } else {
            None
        };
        if let Some(read) = &gpu {
            let nothing = vanta_core::nvml::NvmlReading {
                name: read.name.clone(),
                ..Default::default()
            };
            self.heard_of_card(*read != nothing);
        }
        let (zone_temp, zone_limit) = if wanted.zones {
            let zones = self
                .zones
                .get_or_insert_with(vanta_health::thermal::Zones::open)
                .as_mut()
                .map(|z| z.read())
                .unwrap_or_default();
            vanta_health::thermal::summary(&zones)
        } else {
            (None, None)
        };
        Hardware {
            cpu_temp: cpu.temp,
            cpu_power: cpu.power,
            gpu_temp: gpu.as_ref().and_then(|g| g.temp),
            gpu_power: gpu.as_ref().and_then(|g| g.power),
            vram: gpu.as_ref().and_then(|g| {
                let (used, total) = (g.vram_used_mb?, g.vram_total_mb?);
                (total > 0.0).then(|| used * 100.0 / total)
            }),
            battery: if wanted.battery { win::battery() } else { None },
            cpu_hot: cpu.hot,
            gpu_fan: gpu.as_ref().and_then(|g| g.fan),
            gpu_hot: gpu.as_ref().and_then(|g| g.hot),
            zone_temp,
            zone_limit,
        }
    }

    fn processes(&mut self) -> Vec<Process> {
        let Ok(raw) = self.processes.read() else {
            return Vec::new();
        };
        let usage = self.usage.update(Instant::now(), self.logical, &raw);
        // Every process's program, read once per process.
        let live: HashSet<(u32, i64)> = raw.iter().map(|p| (p.pid, p.create_time)).collect();
        let known = self.programs.len();
        self.programs.retain(|k, _| live.contains(k));
        let mut came_or_went = self.programs.len() != known;
        for p in &raw {
            self.programs
                .entry((p.pid, p.create_time))
                .or_insert_with(|| {
                    came_or_went = true;
                    win::program_of(p.pid)
                });
        }
        let programs: HashMap<u32, &Path> = raw
            .iter()
            .filter_map(|p| {
                Some((
                    p.pid,
                    self.programs.get(&(p.pid, p.create_time))?.as_deref()?,
                ))
            })
            .collect();
        let parents: HashMap<u32, u32> = raw.iter().map(|p| (p.pid, p.parent)).collect();
        let mut top = busiest(
            group(usage, &parents, &programs),
            PROCESSES,
            &programs,
            &self.shown,
        );
        self.shown = top.iter().map(|p| p.pid).collect();
        for p in &mut top {
            p.name = match &p.exe {
                Some(exe) => self
                    .names
                    .entry(exe.clone())
                    .or_insert_with(|| {
                        crate::app_names::file_description(&exe.to_string_lossy())
                            .unwrap_or_else(|| file_stem(&p.name))
                    })
                    .clone(),
                None => file_stem(&p.name),
            };
        }
        // Names of programs no longer running go when a process went.
        if came_or_went {
            let running: HashSet<&Path> = programs.values().copied().collect();
            self.names.retain(|exe, _| running.contains(exe.as_path()));
        }
        top
    }

    fn game(&mut self, modes: bool) -> Game {
        if modes {
            self.frames.want_modes();
        } else {
            self.frames.want();
        }
        let Some(block) = self.frames.read() else {
            return Game::Unknown;
        };
        let now = win::ticks();
        let apps = &block.apps[..(block.count as usize).min(block.apps.len())];
        let drawing: Vec<(u32, f64)> = apps
            .iter()
            .filter(|a| {
                a.pid != 0 && a.fps > 0.0 && now.saturating_sub(a.last_frame_ms) <= DRAWING_MS
            })
            .map(|a| (a.pid, f64::from(a.fps)))
            .collect();
        if drawing.is_empty() {
            return Game::None;
        }
        let mut covering = win::covering_screens();
        // A game with a profile counts in a window too.
        let front = crate::hub::front();
        let front = (front.game && front.pid != 0).then_some(front.pid);
        covering.extend(front);
        let never = |pid: u32| {
            win::program_of(pid).is_some_and(|exe| {
                let name = exe.file_name().unwrap_or_default().to_string_lossy();
                crate::hub::is_never_a_game(&name.to_lowercase())
            })
        };
        let known = Known {
            me: std::process::id(),
            front,
            before: self.played,
        };
        let chosen = choose_game(&drawing, &covering, known, never);
        self.played = chosen.map(|(pid, _)| pid);
        let Some((pid, fps)) = chosen else {
            return Game::None;
        };
        let frames = apps
            .iter()
            .find(|a| a.pid == pid)
            .copied()
            .unwrap_or_default();
        let exe = win::program_of(pid);
        // Asked once for each game: its file is read for it.
        if self.playing.as_ref().map(|(of, _)| of) != exe.as_ref() {
            self.playing = exe.clone().map(|exe| {
                let name = crate::app_names::file_description(&exe.to_string_lossy());
                let name = name.unwrap_or_else(|| {
                    file_stem(&exe.file_name().unwrap_or_default().to_string_lossy())
                });
                (exe, name)
            });
        }
        let name = self.playing.as_ref().map(|(_, n)| n.clone());
        let name = name.unwrap_or_default();
        Game::Playing {
            name,
            fps,
            frame_ms: f64::from(frames.frame_ms),
            frame_sd: f64::from(frames.frame_sd),
            low: f64::from(frames.low_1pct),
            pid,
            exe,
            mode: frames.present_mode(),
        }
    }

    fn drives(&mut self) -> Vec<Drive> {
        read_drives(&mut self.labels)
    }

    fn network(&mut self) -> Option<Network> {
        let index = win::default_route()?;
        let (name, received, sent) = win::octets(index)?;
        let now = Instant::now();
        let before = self.net.replace((index, received, sent, now));
        let (receive, send) = match before {
            Some((i, r, s, at)) if i == index => {
                let secs = now.saturating_duration_since(at).as_secs_f64();
                rates(received.saturating_sub(r), sent.saturating_sub(s), secs)
            }
            _ => (0.0, 0.0),
        };
        Some(Network {
            name: plain(&name),
            receive,
            send,
        })
    }
}

/// The fixed drives now, with their labels (a page made before its first
/// reading lists them).
pub fn drives() -> Vec<Drive> {
    read_drives(&mut HashMap::new())
}

fn read_drives(labels: &mut HashMap<String, String>) -> Vec<Drive> {
    win::fixed_drives()
        .into_iter()
        .filter_map(|letter| {
            let (total, free) = win::space(&letter)?;
            let label = labels
                .entry(letter.clone())
                .or_insert_with(|| win::label(&letter))
                .clone();
            Some(Drive {
                used: total.saturating_sub(free),
                total,
                letter,
                label,
            })
        })
        .collect()
}

/// `text` without the marks that only steer its direction (Windows puts
/// them in an adapter's name in Arabic).
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect::<String>()
        .trim()
        .to_owned()
}

/// A motherboard's maker and model as one name; the model alone when the
/// maker's name is in it already, nothing when the firmware fills in
/// placeholders.
fn board(maker: &str, model: &str) -> String {
    let filler = |s: &str| {
        let l = s.to_ascii_lowercase();
        l.is_empty() || l.contains("to be filled") || l == "default string" || l == "not applicable"
    };
    match (filler(maker), filler(model)) {
        (true, true) => String::new(),
        (true, false) => model.to_owned(),
        (false, true) => maker.to_owned(),
        (false, false)
            if model
                .to_ascii_lowercase()
                .starts_with(&maker.to_ascii_lowercase()) =>
        {
            model.to_owned()
        }
        (false, false) => format!("{maker} {model}"),
    }
}

/// The share of time the processors were busy between two readings of
/// (idle, kernel + user) time, %.
fn busy_share(before: (u64, u64), now: (u64, u64)) -> Option<f64> {
    let idle = now.0.checked_sub(before.0)?;
    let total = now.1.checked_sub(before.1)?;
    if total == 0 {
        return None;
    }
    Some((100.0 * (total.saturating_sub(idle)) as f64 / total as f64).clamp(0.0, 100.0))
}

/// Each engine's share of `elapsed` between two readings of the engines'
/// running times (100 ns), %.
pub fn engine_shares(before: &[i64], now: &[i64], elapsed: Duration) -> Option<Vec<f64>> {
    let span = elapsed.as_nanos() as f64 / 100.0;
    if before.len() != now.len() || now.is_empty() || span <= 0.0 {
        return None;
    }
    Some(
        before
            .iter()
            .zip(now)
            .map(|(a, b)| (100.0 * b.saturating_sub(*a).max(0) as f64 / span).clamp(0.0, 100.0))
            .collect(),
    )
}

/// The busiest engine's share: Task Manager's graphics card usage.
fn busiest_share(shares: &[f64]) -> f64 {
    shares.iter().copied().fold(0.0, f64::max)
}

/// How long each of the `nodes` engines of the card `luid` has run for the
/// process `pid` alone, 100 ns (the scheduler's statistics, as
/// [`Gpu::engines`] come from); none when Windows does not say.
pub fn engine_times(luid: crate::gpu_process::Luid, nodes: usize, pid: u32) -> Option<Vec<i64>> {
    win::process_engine_times(luid, nodes, pid)
}

/// How long the process `pid` has run on the processors, kernel and user,
/// 100 ns; none when Windows does not say.
pub fn cpu_time(pid: u32) -> Option<u64> {
    win::process_cpu_time(pid)
}

/// Bytes received and sent over `secs`, as bits a second.
fn rates(received: u64, sent: u64, secs: f64) -> (f64, f64) {
    if secs <= 0.0 {
        return (0.0, 0.0);
    }
    (received as f64 * 8.0 / secs, sent as f64 * 8.0 / secs)
}

/// One row per app: a process with those it started (and they started)
/// that run its program, as Task Manager groups an app's processes; the
/// row is the first process's, with all their usage. Processes of one
/// program started apart (Windows' service hosts) stay apart.
fn group(
    usage: Vec<vanta_core::process_list::ProcessUsage>,
    parents: &HashMap<u32, u32>,
    programs: &HashMap<u32, &Path>,
) -> Vec<Process> {
    let root = |pid: u32| {
        let Some(exe) = programs.get(&pid) else {
            return pid;
        };
        let mut at = pid;
        // A chain is short; a number reused can make it loop.
        for _ in 0..64 {
            match parents.get(&at) {
                Some(&up) if up != at && programs.get(&up) == Some(exe) => at = up,
                _ => break,
            }
        }
        at
    };
    let roots: Vec<u32> = usage.iter().map(|u| root(u.pid)).collect();
    let mut rows: HashMap<u32, Process> = HashMap::with_capacity(usage.len());
    for (u, r) in usage.into_iter().zip(roots) {
        let row = rows.entry(r).or_insert_with(|| Process {
            pid: r,
            name: String::new(),
            exe: None,
            cpu: 0.0,
            memory: 0,
        });
        // The row is named after its first process.
        if u.pid == r {
            row.name = u.name;
        }
        row.cpu += f64::from(u.cpu_pct);
        row.memory += u.memory;
    }
    rows.into_values().collect()
}

/// The `n` busiest, with their programs: by processor share as shown (a
/// whole percent); among those that read the same, those `before` (the
/// last reading's, in order) keep their order and come first, then by
/// memory. A row moves only when its share, as shown, passes another's.
fn busiest(
    mut all: Vec<Process>,
    n: usize,
    programs: &HashMap<u32, &Path>,
    before: &[u32],
) -> Vec<Process> {
    let place = |pid: u32| before.iter().position(|&p| p == pid).unwrap_or(usize::MAX);
    all.sort_by(|a, b| {
        b.cpu
            .round()
            .total_cmp(&a.cpu.round())
            .then(place(a.pid).cmp(&place(b.pid)))
            .then(b.memory.cmp(&a.memory))
            .then(a.pid.cmp(&b.pid))
    });
    all.truncate(n);
    for p in &mut all {
        p.exe = programs.get(&p.pid).map(|e| e.to_path_buf());
    }
    all
}

/// The processes [`choose_game`] knows of.
#[derive(Clone, Copy)]
struct Known {
    me: u32,
    /// The game in front, when one is.
    front: Option<u32>,
    /// The game of the reading before.
    before: Option<u32>,
}

/// The game among the programs drawing frames (most recently drawn first)
/// whose window covers its screen: the one in front, else the one it was,
/// else the first that can be one (`never`: a browser or a player, whose
/// film on another screen is not the game). Never this process.
fn choose_game(
    drawing: &[(u32, f64)],
    covering: &HashSet<u32>,
    known: Known,
    never: impl Fn(u32) -> bool,
) -> Option<(u32, f64)> {
    let can = |pid: u32| pid != known.me && covering.contains(&pid);
    let is = |wanted: Option<u32>| {
        let found = drawing.iter().copied();
        found
            .into_iter()
            .find(|(pid, _)| Some(*pid) == wanted && can(*pid))
    };
    is(known.front).or_else(|| is(known.before)).or_else(|| {
        drawing
            .iter()
            .copied()
            .find(|(pid, _)| can(*pid) && !never(*pid))
    })
}

/// "chrome.exe" → "chrome".
fn file_stem(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".exe") && name.len() > 4 {
        name[..name.len() - 4].to_owned()
    } else {
        name.to_owned()
    }
}

#[cfg(windows)]
mod win {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::time::Duration;

    use windows::core::{Interface, BOOL, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
        DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    };
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL,
    };
    use windows::Win32::NetworkManagement::IpHelper::{GetBestInterface, GetIfEntry2, MIB_IF_ROW2};
    use windows::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };
    use windows::Win32::System::SystemInformation::{
        GetPhysicallyInstalledSystemMemory, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
    };
    use windows::Win32::System::Threading::{
        GetSystemTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    };

    use super::{board, Memory, System};
    use crate::gpu_process::Luid;

    /// `DRIVE_FIXED`.
    const FIXED: u32 = 3;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn ft(t: FILETIME) -> u64 {
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    }

    /// (idle, kernel + user) time of all the processors, 100 ns.
    pub fn cpu_times() -> Option<(u64, u64)> {
        let (mut idle, mut kernel, mut user) = Default::default();
        // SAFETY: three out-pointers to locals.
        unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
        // Kernel time includes the idle time (Windows' docs).
        Some((ft(idle), ft(kernel) + ft(user)))
    }

    pub fn memory() -> Memory {
        let mut m = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: `m` is a live MEMORYSTATUSEX with its length set.
        if unsafe { GlobalMemoryStatusEx(&mut m) }.is_err() {
            return Memory::default();
        }
        Memory {
            used: m.ullTotalPhys.saturating_sub(m.ullAvailPhys),
            total: m.ullTotalPhys,
        }
    }

    /// The battery's charge (%) and whether it charges; none without a
    /// battery, or when Windows does not know.
    pub fn battery() -> Option<(u8, bool)> {
        use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut s = SYSTEM_POWER_STATUS::default();
        // SAFETY: `s` is a live struct the call fills.
        unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
        // 128: no system battery; 255: unknown.
        if s.BatteryFlag & 128 != 0 || s.BatteryFlag == 255 || s.BatteryLifePercent > 100 {
            return None;
        }
        // 8: charging.
        Some((s.BatteryLifePercent, s.BatteryFlag & 8 != 0))
    }

    /// Milliseconds since Windows started.
    pub fn ticks() -> u64 {
        // SAFETY: no arguments.
        unsafe { GetTickCount64() }
    }

    pub fn up() -> Duration {
        Duration::from_millis(ticks())
    }

    fn kmt_luid(luid: Luid) -> windows::Win32::Foundation::LUID {
        windows::Win32::Foundation::LUID {
            LowPart: luid.1,
            HighPart: luid.0,
        }
    }

    /// How many engines (nodes) the card `luid` has.
    pub fn engine_count(luid: Luid) -> Option<u32> {
        use windows::Wdk::Graphics::Direct3D::{
            D3DKMTQueryStatistics, D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER,
        };
        let mut q = D3DKMT_QUERYSTATISTICS {
            Type: D3DKMT_QUERYSTATISTICS_ADAPTER,
            AdapterLuid: kmt_luid(luid),
            ..Default::default()
        };
        // SAFETY: the query is whole; the answer is written into it,
        // through a pointer made from a unique borrow.
        unsafe { D3DKMTQueryStatistics((&raw mut q).cast_const()) }
            .ok()
            .ok()?;
        // SAFETY: an adapter query answers in AdapterInformation.
        Some(unsafe { q.QueryResult.AdapterInformation.NodeCount }.min(64))
    }

    /// How long each of the `nodes` engines of the card `luid` has run,
    /// 100 ns: the scheduler's statistics, which Task Manager's usage
    /// comes from.
    pub fn engine_times(luid: Luid, nodes: u32) -> Option<Vec<i64>> {
        use windows::Wdk::Graphics::Direct3D::{
            D3DKMTQueryStatistics, D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_NODE,
        };
        let luid = kmt_luid(luid);
        let mut times = Vec::with_capacity(nodes as usize);
        for node in 0..nodes {
            let mut q = D3DKMT_QUERYSTATISTICS {
                Type: D3DKMT_QUERYSTATISTICS_NODE,
                AdapterLuid: luid,
                ..Default::default()
            };
            q.Anonymous.QueryNode.NodeId = node;
            // SAFETY: as above.
            unsafe { D3DKMTQueryStatistics((&raw mut q).cast_const()) }
                .ok()
                .ok()?;
            // SAFETY: a node query answers in NodeInformation.
            times.push(unsafe { q.QueryResult.NodeInformation.GlobalInformation.RunningTime });
        }
        Some(times)
    }

    /// How long each of the `nodes` engines of the card `luid` has run for
    /// the process `pid`, 100 ns.
    pub fn process_engine_times(luid: Luid, nodes: usize, pid: u32) -> Option<Vec<i64>> {
        use windows::Wdk::Graphics::Direct3D::{
            D3DKMTQueryStatistics, D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_PROCESS_NODE,
        };
        // SAFETY: a handle of ours, closed below.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let luid = kmt_luid(luid);
        let mut times = Vec::with_capacity(nodes);
        for node in 0..nodes {
            let mut q = D3DKMT_QUERYSTATISTICS {
                Type: D3DKMT_QUERYSTATISTICS_PROCESS_NODE,
                AdapterLuid: luid,
                hProcess: process,
                ..Default::default()
            };
            q.Anonymous.QueryProcessNode.NodeId = node as u32;
            // SAFETY: a query of ours, alive for the call.
            if unsafe { D3DKMTQueryStatistics((&raw mut q).cast_const()) }
                .ok()
                .is_err()
            {
                times.clear();
                break;
            }
            // SAFETY: a process node query answers in ProcessNodeInformation.
            times.push(unsafe { q.QueryResult.ProcessNodeInformation.RunningTime });
        }
        // SAFETY: the handle opened above.
        let _ = unsafe { CloseHandle(process) };
        (times.len() == nodes).then_some(times)
    }

    /// How long the process `pid` has run on the processors, 100 ns.
    pub fn process_cpu_time(pid: u32) -> Option<u64> {
        use windows::Win32::System::Threading::GetProcessTimes;
        // SAFETY: a handle of ours, closed below.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let (mut made, mut ended, mut kernel, mut user) = Default::default();
        // SAFETY: four out-pointers to locals.
        let read =
            unsafe { GetProcessTimes(process, &mut made, &mut ended, &mut kernel, &mut user) };
        // SAFETY: the handle opened above.
        let _ = unsafe { CloseHandle(process) };
        read.ok()?;
        Some(ft(kernel) + ft(user))
    }

    /// Every hardware graphics card: its LUID and name.
    pub fn adapters() -> Vec<(Luid, String)> {
        crate::gpu_process::adapter_luid_map_ordered()
    }

    /// The card Windows calls high-performance (`DXGI_GPU_PREFERENCE`),
    /// not a software one.
    pub fn high_performance() -> Option<(Luid, String)> {
        // SAFETY: plain factory creation; the interfaces release themselves.
        let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }
            .ok()?
            .cast()
            .ok()?;
        (0..8).find_map(|i| {
            // SAFETY: a live factory; an index past the last fails.
            let adapter: IDXGIAdapter1 = unsafe {
                factory.EnumAdapterByGpuPreference(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            }
            .ok()?;
            // SAFETY: a live adapter.
            let desc = unsafe { adapter.GetDesc1() }.ok()?;
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                return None;
            }
            let end = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            Some((
                (desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart),
                String::from_utf16_lossy(&desc.Description[..end])
                    .trim()
                    .to_owned(),
            ))
        })
    }

    fn reg_text(key: &str, value: &str) -> Option<String> {
        let (k, v) = (wide(key), wide(value));
        let mut buf = [0u16; 256];
        let mut len = (buf.len() * 2) as u32;
        // SAFETY: `buf` holds `len` bytes; the names are NUL-terminated.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(k.as_ptr()),
                PCWSTR(v.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut len),
            )
        }
        .ok()
        .ok()?;
        let chars = (len as usize / 2).min(buf.len());
        let text = String::from_utf16_lossy(&buf[..chars]);
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    fn reg_number(key: &str, value: &str) -> Option<u32> {
        let (k, v) = (wide(key), wide(value));
        let mut n = 0u32;
        let mut len = 4u32;
        // SAFETY: `n` holds `len` bytes; the names are NUL-terminated.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(k.as_ptr()),
                PCWSTR(v.as_ptr()),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut n).cast()),
                Some(&mut len),
            )
        }
        .ok()
        .ok()?;
        Some(n)
    }

    /// Windows' edition, version and build, the processor and the memory
    /// installed (Settings → System → About reads the same).
    pub fn system() -> System {
        const NT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        const BIOS: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
        let build = reg_text(NT, "CurrentBuildNumber").unwrap_or_default();
        let number: u32 = build.parse().unwrap_or(0);
        let windows = reg_text(NT, "ProductName")
            .map(|p| super::product_name(&p, number))
            .unwrap_or_default();
        let ubr = reg_number(NT, "UBR");
        let mut kb = 0u64;
        // SAFETY: an out-pointer to a local.
        let installed = if unsafe { GetPhysicallyInstalledSystemMemory(&mut kb) }.is_ok() {
            kb * 1024
        } else {
            memory().total
        };
        System {
            windows,
            version: reg_text(NT, "DisplayVersion").unwrap_or_default(),
            build: match ubr {
                Some(u) if !build.is_empty() => format!("{build}.{u}"),
                _ => build,
            },
            processor: reg_text(
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                "ProcessorNameString",
            )
            .unwrap_or_default(),
            installed,
            board: board(
                reg_text(BIOS, "BaseBoardManufacturer")
                    .unwrap_or_default()
                    .trim(),
                reg_text(BIOS, "BaseBoardProduct")
                    .unwrap_or_default()
                    .trim(),
            ),
            graphics: Vec::new(),
        }
    }

    /// The program a process runs, when Windows lets it be read.
    pub fn program_of(pid: u32) -> Option<PathBuf> {
        // SAFETY: a plain open; the handle is closed below.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` holds `len` characters; `h` is live.
        let ok = unsafe {
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
        };
        // SAFETY: closing the handle opened above, once.
        unsafe {
            let _ = CloseHandle(h);
        }
        ok.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }

    /// The processes with a visible window that covers a whole screen.
    pub fn covering_screens() -> HashSet<u32> {
        unsafe extern "system" fn each(hwnd: HWND, l: LPARAM) -> BOOL {
            // SAFETY: `l` is the set passed below, alive for EnumWindows.
            let set = unsafe { &mut *(l.0 as *mut HashSet<u32>) };
            // SAFETY: plain queries on a window Windows handed over.
            unsafe {
                if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                    return true.into();
                }
                let mut cloaked = 0u32;
                if DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    (&raw mut cloaked).cast(),
                    std::mem::size_of::<u32>() as u32,
                )
                .is_ok()
                    && cloaked != 0
                {
                    return true.into();
                }
                let mut r = RECT::default();
                if GetWindowRect(hwnd, &mut r).is_err() {
                    return true.into();
                }
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
                if monitor.is_invalid() {
                    return true.into();
                }
                let mut info = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                    return true.into();
                }
                let m = info.rcMonitor;
                if r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
                {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(hwnd, Some(&mut pid));
                    if pid != 0 {
                        set.insert(pid);
                    }
                }
            }
            true.into()
        }
        let mut set = HashSet::new();
        // SAFETY: `set` outlives the call; `each` only uses it during it.
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM((&raw mut set) as isize));
        }
        set
    }

    /// "C:", "D:", … of the fixed drives.
    pub fn fixed_drives() -> Vec<String> {
        // SAFETY: no arguments.
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| format!("{}:", char::from(b'A' + i)))
            .filter(|d| {
                let root = wide(&format!("{d}\\"));
                // SAFETY: a NUL-terminated root.
                let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
                kind == FIXED
            })
            .collect()
    }

    /// (total, free) bytes of a drive.
    pub fn space(letter: &str) -> Option<(u64, u64)> {
        let root = wide(&format!("{letter}\\"));
        let (mut total, mut free) = (0u64, 0u64);
        // SAFETY: a NUL-terminated root and out-pointers to locals.
        unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(root.as_ptr()),
                None,
                Some(&mut total),
                Some(&mut free),
            )
        }
        .ok()?;
        (total > 0).then_some((total, free))
    }

    /// A drive's volume label; empty when it has none.
    pub fn label(letter: &str) -> String {
        let root = wide(&format!("{letter}\\"));
        let mut name = [0u16; 261];
        // SAFETY: a NUL-terminated root and a buffer of its stated size.
        let ok = unsafe {
            GetVolumeInformationW(
                PCWSTR(root.as_ptr()),
                Some(&mut name),
                None,
                None,
                None,
                None,
            )
        };
        if ok.is_err() {
            return String::new();
        }
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        String::from_utf16_lossy(&name[..end])
    }

    /// The interface of the default route.
    pub fn default_route() -> Option<u32> {
        let mut index = 0u32;
        // SAFETY: an out-pointer to a local; 0.0.0.0 is the default route.
        (unsafe { GetBestInterface(0, &mut index) } == 0).then_some(index)
    }

    /// An interface's name and its bytes received and sent.
    pub fn octets(index: u32) -> Option<(String, u64, u64)> {
        let mut row = MIB_IF_ROW2 {
            InterfaceIndex: index,
            ..Default::default()
        };
        // SAFETY: `row` is live, its index set.
        unsafe { GetIfEntry2(&mut row) }.ok().ok()?;
        let end = row
            .Alias
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(row.Alias.len());
        Some((
            String::from_utf16_lossy(&row.Alias[..end]),
            row.InOctets,
            row.OutOctets,
        ))
    }
}

/// Windows 11 still names itself "Windows 10 …" in the registry; its
/// build (22000 and later) tells.
fn product_name(registry: &str, build: u32) -> String {
    if build >= 22_000 {
        if let Some(rest) = registry.strip_prefix("Windows 10") {
            return format!("Windows 11{rest}");
        }
    }
    registry.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_core::process_list::ProcessUsage;

    fn usage(pid: u32, name: &str, cpu: f32, memory: u64) -> ProcessUsage {
        ProcessUsage {
            pid,
            name: name.into(),
            cpu_pct: cpu,
            memory,
            read_bytes: 0,
            write_bytes: 0,
        }
    }

    #[test]
    fn the_busiest_come_first_then_the_largest() {
        let top = busiest(
            group(
                vec![
                    usage(1, "a.exe", 0.0, 10),
                    usage(2, "b.exe", 5.0, 1),
                    usage(3, "c.exe", 0.0, 30),
                    usage(4, "d.exe", 12.5, 1),
                ],
                &HashMap::new(),
                &HashMap::new(),
            ),
            3,
            &HashMap::new(),
            &[],
        );
        let pids: Vec<u32> = top.iter().map(|p| p.pid).collect();
        assert_eq!(pids, [4, 2, 3]);
    }

    #[test]
    fn rows_that_read_the_same_keep_their_places() {
        let read = |shares: [f32; 3], before: &[u32]| {
            let top = busiest(
                group(
                    vec![
                        usage(1, "a.exe", shares[0], 300),
                        usage(2, "b.exe", shares[1], 200),
                        usage(3, "c.exe", shares[2], 100),
                    ],
                    &HashMap::new(),
                    &HashMap::new(),
                ),
                2,
                &HashMap::new(),
                before,
            );
            top.iter().map(|p| p.pid).collect::<Vec<u32>>()
        };
        // All read 1 %: the largest first, whichever is a little busier.
        assert_eq!(read([0.6, 1.4, 1.2], &[]), [1, 2]);
        // Then they keep their places while they read the same...
        assert_eq!(read([0.6, 1.4, 1.2], &[2, 1]), [2, 1]);
        assert_eq!(read([0.6, 1.4, 1.2], &[3, 2]), [3, 2]);
        // ...and one moves up when it reads more.
        assert_eq!(read([0.6, 1.4, 1.6], &[1, 2]), [3, 1]);
        assert_eq!(read([0.4, 1.4, 1.2], &[1, 2]), [2, 3]);
    }

    #[test]
    fn an_apps_processes_are_one_row_and_service_hosts_are_not() {
        let chrome = PathBuf::from(r"C:\Chrome\chrome.exe");
        let host = PathBuf::from(r"C:\Windows\System32\svchost.exe");
        let services = PathBuf::from(r"C:\Windows\System32\services.exe");
        let programs: HashMap<u32, &Path> = [
            (10, chrome.as_path()),
            (11, chrome.as_path()),
            (12, chrome.as_path()),
            (5, services.as_path()),
            (20, host.as_path()),
            (21, host.as_path()),
        ]
        .into_iter()
        .collect();
        // 12 was started by 11, which 10 started; the hosts by services.
        let parents: HashMap<u32, u32> = [(10, 1), (11, 10), (12, 11), (20, 5), (21, 5), (5, 4)]
            .into_iter()
            .collect();
        let rows = busiest(
            group(
                vec![
                    usage(10, "chrome.exe", 1.0, 100),
                    usage(11, "chrome.exe", 2.0, 200),
                    usage(12, "chrome.exe", 3.0, 300),
                    usage(20, "svchost.exe", 4.0, 10),
                    usage(21, "svchost.exe", 0.5, 10),
                    usage(5, "services.exe", 0.0, 5),
                ],
                &parents,
                &programs,
            ),
            5,
            &programs,
            &[],
        );
        let got: Vec<(u32, f64, u64)> = rows.iter().map(|p| (p.pid, p.cpu, p.memory)).collect();
        assert_eq!(
            got,
            [(10, 6.0, 600), (20, 4.0, 10), (21, 0.5, 10), (5, 0.0, 5)]
        );
        assert_eq!(rows[0].exe.as_deref(), Some(chrome.as_path()));
    }

    #[test]
    fn busy_share_is_what_was_not_idle() {
        assert_eq!(busy_share((100, 1000), (175, 1100)), Some(25.0));
        assert_eq!(busy_share((100, 1000), (100, 1000)), None);
        assert_eq!(busy_share((200, 1000), (100, 1100)), None);
    }

    #[test]
    fn the_card_is_as_busy_as_its_busiest_engine() {
        let second = Duration::from_secs(1);
        let busiest_engine =
            |a: &[i64], b: &[i64], d| engine_shares(a, b, d).as_deref().map(busiest_share);
        // 10 000 000 × 100 ns = a second.
        assert_eq!(
            engine_shares(&[0, 100, 5], &[2_500_000, 7_000_100, 5], second),
            Some(vec![25.0, 70.0, 0.0])
        );
        assert_eq!(
            busiest_engine(&[0, 100, 5], &[2_500_000, 7_000_100, 5], second),
            Some(70.0)
        );
        assert_eq!(busiest_engine(&[0], &[20_000_000], second), Some(100.0));
        assert_eq!(busiest_engine(&[0, 0], &[1], second), None);
        assert_eq!(busiest_engine(&[0], &[1], Duration::ZERO), None);
    }

    #[test]
    fn rates_are_bits_a_second() {
        assert_eq!(rates(1000, 500, 2.0), (4000.0, 2000.0));
        assert_eq!(rates(1000, 500, 0.0), (0.0, 0.0));
    }

    #[test]
    fn a_game_covers_its_screen_and_is_not_vanta() {
        let covering: HashSet<u32> = [7, 9].into_iter().collect();
        // Most recently drawn first: 5 draws but does not cover a screen;
        // 9 is this process.
        let drawing = [(5, 60.0), (9, 144.0), (7, 240.0)];
        let known = Known {
            me: 9,
            front: None,
            before: None,
        };
        let any = |_: u32| false;
        assert_eq!(
            choose_game(&drawing, &covering, known, any),
            Some((7, 240.0))
        );
        assert_eq!(choose_game(&drawing[..2], &covering, known, any), None);
    }

    #[test]
    fn a_film_on_another_screen_is_not_the_game() {
        // Both cover a screen; the browser (3) drew last.
        let covering: HashSet<u32> = [3, 7, 8].into_iter().collect();
        let drawing = [(3, 60.0), (7, 120.0), (8, 90.0)];
        let browser = |pid: u32| pid == 3;
        let known = |front, before| Known {
            me: 9,
            front,
            before,
        };
        let chosen =
            |front, before| choose_game(&drawing, &covering, known(front, before), browser);
        assert_eq!(chosen(None, None), Some((7, 120.0)));
        // The one in front, whichever drew last; and it stays the game
        // while it still draws and nothing else came to the front.
        assert_eq!(chosen(Some(8), Some(7)), Some((8, 90.0)));
        assert_eq!(chosen(None, Some(8)), Some((8, 90.0)));
        // The film alone: no game.
        assert_eq!(
            choose_game(&drawing[..1], &covering, known(None, Some(7)), browser),
            None
        );
    }

    #[test]
    fn windows_11_is_named_by_its_build() {
        assert_eq!(product_name("Windows 10 Home", 26300), "Windows 11 Home");
        assert_eq!(product_name("Windows 10 Pro", 19045), "Windows 10 Pro");
    }

    #[test]
    fn marks_of_direction_leave_a_name() {
        assert_eq!(plain("\u{200f}\u{200f}شبكة Wi-Fi"), "شبكة Wi-Fi");
        assert_eq!(plain("Ethernet"), "Ethernet");
    }

    #[test]
    fn a_board_is_its_maker_and_model() {
        assert_eq!(
            board("ASUSTeK COMPUTER INC.", "ROG STRIX B550-F"),
            "ASUSTeK COMPUTER INC. ROG STRIX B550-F"
        );
        assert_eq!(
            board("Microsoft Corporation", "Virtual Machine"),
            "Microsoft Corporation Virtual Machine"
        );
        assert_eq!(board("HP", "HP 8603"), "HP 8603");
        assert_eq!(board("To be filled by O.E.M.", "Default string"), "");
        assert_eq!(board("", "B450M"), "B450M");
    }

    #[test]
    fn a_file_name_loses_its_exe() {
        assert_eq!(file_stem("chrome.exe"), "chrome");
        assert_eq!(file_stem("Registry"), "Registry");
        assert_eq!(file_stem("A.EXE"), "A");
    }
}

#[cfg(test)]
mod live {
    use std::sync::mpsc;

    use super::*;

    /// They share the one thread: each test of it has it alone.
    static ALONE: Mutex<()> = Mutex::new(());

    fn alone() -> std::sync::MutexGuard<'static, ()> {
        ALONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The readings of this computer make sense, come once a second, and
    /// stop with the last watch.
    #[test]
    fn reads_this_computer_while_watched() {
        let _alone = alone();
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let w = watch(move |r| {
            if let Ok(t) = tx.lock() {
                let _ = t.send((Instant::now(), r.clone()));
            }
        });
        let readings: Vec<(Instant, Reading)> = (0..3)
            .map(|_| rx.recv_timeout(Duration::from_secs(5)).expect("a reading"))
            .collect();
        drop(w);
        let gaps: Vec<f64> = readings
            .windows(2)
            .map(|p| p[1].0.duration_since(p[0].0).as_secs_f64())
            .collect();
        for g in &gaps {
            assert!((0.8..1.4).contains(g), "a second apart: {gaps:?}");
        }
        let (_, r) = &readings[2];
        let cpu = r
            .cpu
            .expect("the processors' share from the second reading on");
        assert!((0.0..=100.0).contains(&cpu));
        assert!(r.memory.total > 0 && r.memory.used <= r.memory.total);
        assert!(r.drives.iter().any(|d| d.total > 0 && d.used <= d.total));
        assert!(!r.processes.is_empty() && r.processes.len() <= PROCESSES);
        assert!(r.up > Duration::ZERO);
        assert!(r.system.windows.starts_with("Windows"), "{:?}", r.system);
        assert!(!r.system.processor.is_empty() && r.system.installed >= r.memory.total);
        if let Some(gpu) = &r.gpu {
            assert!(!gpu.name.is_empty());
            assert!(gpu.load.is_none_or(|l| (0.0..=100.0).contains(&l)));
        }
        // The thread ends within its wait.
        let end = Instant::now() + Duration::from_secs(3);
        while running() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!running(), "the readings' thread ended with the last watch");
        eprintln!("{r:#?}");
    }

    /// The overlay reads the processor's share each second, the alerts a
    /// temperature every five: a reading for one leaves the other's share
    /// as it was, and only what nobody watches begins again.
    #[test]
    fn a_reading_for_one_does_not_end_anothers_share() {
        let share = Needs {
            cpu: true,
            ..Needs::default()
        };
        let other = Needs {
            memory: true,
            ..Needs::default()
        };
        let mut readers = Readers::new();
        let rest = || std::thread::sleep(Duration::from_millis(60));
        rest();
        assert!(readers.read(share, share).cpu.is_some());
        rest();
        assert!(readers.read(other, share.or(other)).cpu.is_none());
        rest();
        assert!(readers.read(share, share.or(other)).cpu.is_some());
        let _ = readers.read(other, other);
        rest();
        assert!(readers.read(share, share).cpu.is_none(), "it begins again");
    }

    /// A watcher that is in no hurry is read for in its own time, and with
    /// one that is, when their times come near each other.
    #[test]
    fn a_slow_watcher_wakes_nothing_in_between() {
        let _alone = alone();
        type Times = Arc<Mutex<Vec<Instant>>>;
        let heard = |w: &Times| w.lock().unwrap().clone();
        let (slow, quick) = (Times::default(), Times::default());
        let to = Arc::clone(&slow);
        let three = Duration::from_secs(3);
        let first = watch_every(Needs::default(), three, move |_| {
            to.lock().unwrap().push(Instant::now());
        });
        let end = Instant::now() + Duration::from_secs(10);
        while heard(&slow).len() < 2 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        let at = heard(&slow);
        let gap = at[1] - at[0];
        assert!(gap > Duration::from_millis(2_900), "{gap:?}");
        // One that is in a hurry has its reading at once, then its second.
        let to = Arc::clone(&quick);
        let second = watch_with(Needs::default(), move |_| {
            to.lock().unwrap().push(Instant::now());
        });
        std::thread::sleep(Duration::from_millis(3_600));
        drop((first, second));
        let (at, quick) = (heard(&slow), heard(&quick));
        assert!((4..=5).contains(&quick.len()), "{}", quick.len());
        assert_eq!(at.len(), 3, "its own time only");
        let with = |t: &Instant| {
            quick
                .iter()
                .map(|q| t.max(q).duration_since(*t.min(q)))
                .min()
        };
        assert!(with(&at[2]) < Some(Duration::from_millis(100)), "together");
    }

    /// What one reading costs, each part (printed; run by hand with
    /// `--ignored --nocapture`).
    #[test]
    #[ignore = "prints costs; by hand"]
    fn what_a_reading_costs() {
        let mut readers = Readers::new();
        for _ in 0..3 {
            let _ = readers.read(Needs::OVERVIEW, Needs::OVERVIEW);
            std::thread::sleep(EVERY);
        }
        // The processor's time as Windows counts it for this thread: its
        // cycles, a millisecond's worth measured by a spin.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
        }
        let cycles = || {
            let mut c = 0u64;
            // SAFETY: -2 is this thread's pseudo handle; `c` is written.
            let _ = unsafe { QueryThreadCycleTime(-2, &mut c) };
            c
        };
        let (c, t) = (cycles(), Instant::now());
        while t.elapsed() < Duration::from_millis(300) {}
        let per_ms = (cycles() - c) as f64 / 300.0;
        let time = |name: &str, f: &mut dyn FnMut()| {
            let (c, t) = (cycles(), Instant::now());
            for _ in 0..20 {
                f();
            }
            eprintln!(
                "{name}: {:.3} ms, processor {:.3} ms",
                t.elapsed().as_secs_f64() * 1000.0 / 20.0,
                (cycles() - c) as f64 / per_ms / 20.0
            );
        };
        time("cpu", &mut || {
            let _ = win::cpu_times();
        });
        time("memory", &mut || {
            let _ = win::memory();
        });
        let nodes = readers.nodes;
        time("gpu", &mut || {
            let _ = readers
                .gpu
                .as_ref()
                .map(|(luid, _)| win::engine_times(*luid, nodes));
        });
        time("game", &mut || {
            let _ = readers.game(false);
        });
        time("windows covering", &mut || {
            let _ = win::covering_screens();
        });
        time("processes", &mut || {
            let _ = readers.processes();
        });
        time("drives", &mut || {
            let _ = readers.drives();
        });
        time("network", &mut || {
            let _ = readers.network();
        });
        let everything = Sensors {
            cpu: true,
            gpu: vanta_core::nvml::Wanted::ALL,
            battery: true,
            zones: true,
        };
        // The overlay's first readings: the processor's and the graphics
        // card's temperatures.
        let temperatures = Sensors {
            cpu: true,
            gpu: vanta_core::nvml::Wanted {
                temp: true,
                ..Default::default()
            },
            battery: false,
            zones: false,
        };
        time("hardware, all", &mut || {
            let _ = readers.hardware(everything, everything);
        });
        time("hardware, the temperatures", &mut || {
            let _ = readers.hardware(temperatures, temperatures);
        });
        let mut processor = vanta_fps::processor::Reader::default();
        time("hardware: the processor's (the service's)", &mut || {
            let _ = processor.read();
        });
        time("hardware: the battery", &mut || {
            let _ = win::battery();
        });
        time("hardware: the thermal zones", &mut || {
            let _ = readers.zones.as_mut().map(|z| z.as_mut().map(|z| z.read()));
        });
        time("all (the Overview's)", &mut || {
            let _ = readers.read(Needs::OVERVIEW, Needs::OVERVIEW);
        });
        let overlay = Needs {
            cpu: true,
            memory: true,
            gpu: true,
            frames: true,
            hardware: temperatures,
            ..Needs::default()
        };
        time("all (the overlay's)", &mut || {
            let _ = readers.read(overlay, overlay);
        });
    }
}
