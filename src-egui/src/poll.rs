//! Background poll loop and the data types exchanged with the UI thread.
//!
//! `poll_loop` runs on the tokio runtime, samples hardware once per second, and
//! sends a [`PollStats`] snapshot to the egui UI thread. Extracted from `main.rs`.

use crate::gpu_process::{self, GpuEngineQuery, GpuProcessInfo};
use crate::lock_ext::LockSafe;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{
    CpuRefreshKind, DiskRefreshKind, Disks, MemoryRefreshKind, Networks, RefreshKind, System,
};
use tzt_core::{debug, hardware, lhm, logging, microphone, process_list, settings};

// ── Poll mode ─────────────────────────────────────────────────────────────────

/// How much work `poll_loop` does per tick. Shared with the UI thread via
/// [`PollModeHandle`] so it can be switched live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollMode {
    /// Everything — the process that renders the dashboard.
    Full,
    /// The main app in wallpaper mode, where the `vanta-wallpaper` host
    /// owns the dashboard: everything the main app still shows or checks
    /// itself — the game overlay, the tray hover card and the threshold
    /// alerts (#299: a paused main app left both frozen). Skips the GPU-per-app
    /// query, the top-process list and session recording (the host records —
    /// recording here too would duplicate rows).
    Light,
}

/// Lock-free, cloneable handle to a [`PollMode`].
#[derive(Clone)]
pub struct PollModeHandle(Arc<AtomicU8>);

impl PollModeHandle {
    pub fn new(mode: PollMode) -> Self {
        Self(Arc::new(AtomicU8::new(mode as u8)))
    }

    pub fn set(&self, mode: PollMode) {
        self.0.store(mode as u8, Ordering::Relaxed);
    }

    pub fn get(&self) -> PollMode {
        match self.0.load(Ordering::Relaxed) {
            x if x == PollMode::Light as u8 => PollMode::Light,
            _ => PollMode::Full,
        }
    }
}

// ── Who is looking ────────────────────────────────────────────────────────────

/// How often the sensors are read: only as often as someone needs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// Nobody shows a reading and nothing checks one: nothing is read.
    Asleep,
    /// Only the alerts check the readings.
    Slow,
    /// A reading is on screen (the overlay, a window, the tray's card) or a
    /// session is being recorded: every second.
    Full,
}

/// How long after the last look the readings still count as shown.
const LOOK_LASTS_MS: u64 = 2500;
/// Between two reads when only the alerts need them.
const SLOW_EVERY: Duration = Duration::from_secs(5);

/// The pace for what is going on.
pub fn pace_for(ms_since_look: Option<u64>, recording: bool, alerts: bool) -> Pace {
    if recording || ms_since_look.is_some_and(|ms| ms <= LOOK_LASTS_MS) {
        Pace::Full
    } else if alerts {
        Pace::Slow
    } else {
        Pace::Asleep
    }
}

/// When a reading was last drawn, in milliseconds since the first call
/// plus one (0: never).
static LOOKED_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RECORDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ALERTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
/// Whether anything has set a pace: a program that never says who is
/// looking (the wallpaper host) reads every second, as it always has.
static PACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

fn pace() -> Pace {
    if !PACED.load(Ordering::Relaxed) {
        return Pace::Full;
    }
    let at = LOOKED_AT.load(Ordering::Relaxed);
    pace_for(
        (at != 0).then(|| now_ms().saturating_sub(at)),
        RECORDING.load(Ordering::Relaxed),
        ALERTS.load(Ordering::Relaxed),
    )
}

/// Says a reading is being drawn now (the overlay, a window with readings,
/// the tray's card): called each frame that draws one. The first call after
/// a rest wakes the sensors at once.
pub fn looked() {
    crate::counters::count("readings drawn");
    let before = pace();
    LOOKED_AT.store(now_ms(), Ordering::Relaxed);
    PACED.store(true, Ordering::Relaxed);
    if before != Pace::Full {
        WAKE.notify_one();
    }
}

/// Says what needs the readings with nothing on screen: a session being
/// recorded, the alerts.
pub fn set_needs(recording: bool, alerts: bool) {
    let before = pace();
    RECORDING.store(recording, Ordering::Relaxed);
    ALERTS.store(alerts, Ordering::Relaxed);
    PACED.store(true, Ordering::Relaxed);
    if pace() != before {
        WAKE.notify_one();
    }
}

type SampleListener = Box<dyn Fn() + Send + Sync>;
static ON_SAMPLE: Mutex<Vec<SampleListener>> = Mutex::new(Vec::new());

/// Has `f` called after each new set of readings (to wake whoever draws
/// or checks them).
pub fn on_sample(f: impl Fn() + Send + Sync + 'static) {
    ON_SAMPLE.lock_safe().push(Box::new(f));
}

// ── Data types exchanged between poll thread and UI thread ────────────────────

#[derive(Clone, Debug, Default)]
pub struct DriveInfo {
    pub fs: String,
    pub used: u64,
    pub total: u64,
    pub pct: u8,
    pub temp: Option<f64>,
    pub model: String,
    pub kind: tzt_core::stats::DiskKind,
}

#[derive(Clone, Debug, Default)]
pub struct ProcessInfo {
    pub name: String,
    pub cpu: f32,
    pub mem_mb: u64,
}

#[derive(Clone, Debug, Default)]
pub struct PollStats {
    // CPU
    pub cpu_load: u8,
    pub cpu_temp: Option<f64>,
    pub cpu_freq_mhz: f64,
    pub cpu_power: Option<f64>,
    pub cpu_cores: Vec<u8>,
    // GPU
    pub gpu_load: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub gpu_hotspot: Option<f64>,
    pub gpu_mem_temp: Option<f64>,
    pub gpu_freq_mhz: Option<f64>,
    pub gpu_mem_freq_mhz: Option<f64>,
    pub gpu_vram_used_mb: Option<f64>,
    pub gpu_vram_total_mb: Option<f64>,
    pub gpu_power: Option<f64>,
    pub total_gpu_power: Option<f64>,
    pub gpu_fan: Option<f64>,
    pub gpu_d3d_3d: Option<f64>,
    pub gpu_d3d_vdec: Option<f64>,
    // RAM
    pub ram_used: u64,
    pub ram_total: u64,
    pub ram_spec: String,
    pub ram_details: String,
    // Network
    pub net_up_mbps: f64,
    pub net_down_mbps: f64,
    pub net_iface: String,
    pub net_ping_ms: Option<f64>,
    pub net_ping_wan_ms: Option<f64>,
    // Disk
    pub disk_read_mbps: f64,
    pub disk_write_mbps: f64,
    pub disk_drives: Vec<DriveInfo>,
    // Motherboard (LHM)
    pub mb_fans: Vec<(String, f64)>,
    pub mb_temps: Vec<(String, f64)>,
    pub mb_voltages: Vec<(String, f64)>,
    pub mb_chip: Option<String>,
    pub mb_board: Option<String>,
    // Battery
    pub battery_present: bool,
    pub battery_charge_pct: Option<u8>,
    pub battery_charging: Option<bool>,
    pub battery_time_mins: Option<u32>,
    pub battery_power_w: Option<f64>,
    // Processes
    pub processes: Vec<ProcessInfo>,
    // Per-process GPU engine usage (PDH \GPU Engine counters), top rows by util
    pub gpu_processes: Vec<GpuProcessInfo>,

    // The microphone's mute as Windows sees it (#425): `None` = no
    // microphone, `Some(muted)` — the header's glyph and the tray's row,
    // polled here so the wallpaper host shows it too
    pub microphone: Option<bool>,
    // The program in the foreground's frame rate, from the vanta-fps
    // service (`None` while nothing in front is drawing, or no service):
    // frames per second, average frame time (ms) and the 1 % low.
    pub fps: Option<f32>,
    pub frame_ms: Option<f32>,
    pub fps_low: Option<f32>,
    // What is playing (NOW PLAYING panel, #718): read only while that panel
    // shows, never in Light mode, never logged or recorded
    pub media: Option<tzt_core::media::NowPlaying>,
    // System
    pub uptime_secs: u64,
    pub hostname: String,
    pub cpu_model: String,
    pub model_name: String,   // product model, e.g. "ROG GM700TZ"
    pub system_brand: String, // brand key, e.g. "asus-rog"
    pub gpu_name: String,     // GPU display name, e.g. "AMD Radeon RX 9070 XT"
    pub ram_temp: Option<f64>,
    pub gpu_devices: Vec<(String, f64)>,
    /// The GPU picked in Settings when the sensor service doesn't send it
    /// (`LhmData::gpu_missing`, #528).
    pub gpu_missing: Option<String>,
    // Meta
    pub lhm_connected: bool,
}

fn lhm_temp_for_model(wmi_model: &str, disk_temps: &[(String, f64)]) -> Option<f64> {
    let needle = wmi_model.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    disk_temps.iter().find_map(|(name, temp)| {
        let hay = name.trim().to_lowercase();
        if hay == needle || hay.contains(&needle) || needle.contains(&hay) {
            Some(*temp)
        } else {
            None
        }
    })
}

// ── Logging helpers ───────────────────────────────────────────────────────────

/// Copies NVML's readings into the GPU fields the sensor service would fill.
fn fill_from_nvml(data: &mut lhm::LhmData, r: &tzt_core::nvml::NvmlReading) {
    data.gpu_load = r.load;
    data.gpu_temp = r.temp;
    data.gpu_freq = r.freq;
    data.gpu_mem_freq = r.mem_freq;
    data.gpu_power = r.power;
    data.total_gpu_power = r.power;
    data.gpu_fan = r.fan;
    data.vram_used = r.vram_used_mb;
    data.vram_total = r.vram_total_mb;
    if data.gpu_name.is_none() {
        data.gpu_name.clone_from(&r.name);
    }
}

fn poll_stats_to_log_payload(
    s: &PollStats,
    active_profile: Option<String>,
) -> tzt_core::stats::StatsPayload {
    use tzt_core::stats::{
        BatteryStats, CpuStats, DiskDrive, DiskStats, GpuStats, MotherboardStats, NetStats,
        ProcessEntry, RamStats, StatsPayload,
    };
    StatsPayload {
        cpu: CpuStats {
            load: s.cpu_load,
            cores: s.cpu_cores.clone(),
            temp: s.cpu_temp,
            freq: s.cpu_freq_mhz,
            power: s.cpu_power,
        },
        gpu: GpuStats {
            name: Some(s.gpu_name.clone()),
            load: s.gpu_load,
            temp: s.gpu_temp,
            hotspot: s.gpu_hotspot,
            freq: s.gpu_freq_mhz,
            mem_freq: s.gpu_mem_freq_mhz,
            vram_used: s.gpu_vram_used_mb,
            vram_total: s.gpu_vram_total_mb,
            fan_speed: s.gpu_fan,
            power: s.gpu_power,
            d3d_3d: s.gpu_d3d_3d,
            d3d_vdec: s.gpu_d3d_vdec,
            available_gpus: s.gpu_devices.clone(),
        },
        ram: RamStats {
            total: s.ram_total,
            used: s.ram_used,
            free: s.ram_total.saturating_sub(s.ram_used),
            spec: s.ram_spec.clone(),
            details: String::new(),
            temp: s.ram_temp,
        },
        net: NetStats {
            up: s.net_up_mbps,
            down: s.net_down_mbps,
            iface: s.net_iface.clone(),
            ping_ms: s.net_ping_ms,
        },
        disk: DiskStats {
            read: s.disk_read_mbps,
            write: s.disk_write_mbps,
            drives: s
                .disk_drives
                .iter()
                .map(|d| DiskDrive {
                    fs: d.fs.clone(),
                    size: d.total,
                    used: d.used,
                    pct: d.pct,
                    temp: d.temp,
                    model: d.model.clone(),
                    kind: d.kind,
                })
                .collect(),
        },
        motherboard: MotherboardStats {
            fans: s.mb_fans.clone(),
            temps: s.mb_temps.clone(),
            voltages: s.mb_voltages.clone(),
            chip: s.mb_chip.clone(),
            board: s.mb_board.clone(),
        },
        battery: BatteryStats {
            present: s.battery_present,
            charge_pct: s.battery_charge_pct,
            charging: s.battery_charging,
            time_remaining_mins: s.battery_time_mins,
            power_w: s.battery_power_w,
        },
        top_processes: s
            .processes
            .iter()
            .map(|p| ProcessEntry {
                name: p.name.clone(),
                cpu: p.cpu,
                mem_mb: p.mem_mb,
            })
            .collect(),
        system_uptime_secs: s.uptime_secs,
        lhm_connected: s.lhm_connected,
        active_profile,
    }
}

// ── Battery cache ─────────────────────────────────────────────────────────────

/// `(charge %, charging, minutes left, watts)` from `sample_battery_wmi`.
type BatteryCache = (u8, bool, Option<u32>, Option<f64>);

/// How often WMI is asked for the battery's numbers — only on a PC that has
/// a battery; whether it has one is `hardware::system_battery_present`
/// (`GetSystemPowerStatus`), asked every tick for next to nothing (#473).
const BATTERY_TTL: Duration = Duration::from_secs(10);

/// When to read the battery over WMI and when to run `probe_wmi_status`.
/// The clock and the presence are passed in so the decisions are testable.
#[derive(Default)]
struct BatteryPoll {
    /// When WMI was last asked.
    asked: Option<Instant>,
    /// The last reading WMI gave — kept through a one-off miss, so a laptop
    /// doesn't flip to "no battery" for it (#473).
    good: Option<BatteryCache>,
    /// `probe_wmi_status` already ran in the current run of misses.
    probed: bool,
}

impl BatteryPoll {
    /// Whether WMI should be asked now: never without a battery (#464,
    /// #473), every `BATTERY_TTL` with one — after a miss too.
    fn is_stale(&self, now: Instant, present: bool) -> bool {
        present
            && self
                .asked
                .is_none_or(|t| now.duration_since(t) >= BATTERY_TTL)
    }

    /// Stores a reading. Returns `true` when `probe_wmi_status` should run:
    /// only on the first miss of a run of misses, to log once why WMI failed.
    fn record(&mut self, now: Instant, reading: Option<BatteryCache>) -> bool {
        self.asked = Some(now);
        if let Some(reading) = reading {
            self.good = Some(reading);
            self.probed = false;
            return false;
        }
        !std::mem::replace(&mut self.probed, true)
    }

    /// The reading to show: none without a battery; with one, the last good
    /// reading (none before the first — the panels would show 0 %).
    fn cached(&self, present: bool) -> Option<BatteryCache> {
        if present {
            self.good
        } else {
            None
        }
    }
}

/// A Windows filter binding on an adapter (`WiFi-Native WiFi Filter
/// Driver-0000`, `Ethernet-QoS Packet Scheduler-0000`): sysinfo lists it
/// beside the adapter with the same traffic, so picking the busiest
/// interface flipped between the two each tick (#668).
fn is_filter_binding(name: &str) -> bool {
    name.rsplit_once('-').is_some_and(|(adapter, suffix)| {
        !adapter.is_empty() && suffix.len() == 4 && suffix.bytes().all(|b| b.is_ascii_digit())
    })
}

// ── Poll loop (tokio runtime) ─────────────────────────────────────────────────

/// Which pings this tick sends (#468): the gateway's while the Network panel
/// shows, the overlay shows its PING, or a recording is running (the CSV
/// has it); `1.1.1.1` only for the Network panel. A monitor shouldn't go out
/// on the network for a value nobody sees. In light mode (the wallpaper host
/// draws the dashboard) the Network panel is the host's, not this loop's.
fn pings_wanted(s: &settings::Settings, light: bool, recording: bool) -> (bool, bool) {
    let net_shown = !light && s.visible_panels.iter().any(|p| p == "net");
    let overlay = s.overlay_enabled && s.overlay_metrics.iter().any(|m| m == "net_ping");
    (net_shown || overlay || recording, net_shown)
}

pub async fn poll_loop(
    tx: mpsc::SyncSender<PollStats>,
    dir: PathBuf,
    _preferred_gpu: Arc<Mutex<Option<String>>>,
    settings_arc: Arc<Mutex<settings::Settings>>,
    mode: PollModeHandle,
    // Control Center (#187) active profile id, updated by the UI thread
    // whenever `ControlState.active_profile` changes. `None` forever on the
    // wallpaper host, which never connects to the control pipe.
    active_profile: Arc<Mutex<Option<String>>>,
) {
    let ram_spec = tokio::task::spawn_blocking(hardware::detect_ram_spec)
        .await
        .unwrap_or_default();
    debug::log_debug(&dir, &format!("hardware: ram_spec={ram_spec}"));
    let ram_details = tokio::task::spawn_blocking(hardware::detect_ram_details)
        .await
        .unwrap_or_default();
    debug::log_debug(&dir, &format!("hardware: ram_details={ram_details}"));
    let disk_model_map: HashMap<String, String> =
        tokio::task::spawn_blocking(hardware::detect_disk_model_map)
            .await
            .unwrap_or_default();
    debug::log_debug(
        &dir,
        &format!("hardware: disk_model_map entries={}", disk_model_map.len()),
    );
    let disk_type_map: HashMap<String, tzt_core::stats::DiskKind> =
        tokio::task::spawn_blocking(hardware::detect_disk_type_map)
            .await
            .unwrap_or_default();
    debug::log_debug(
        &dir,
        &format!("hardware: disk_type_map entries={}", disk_type_map.len()),
    );
    let ping_target = tokio::task::spawn_blocking(hardware::detect_ping_target)
        .await
        .unwrap_or_else(|_| "1.1.1.1".to_string());
    debug::log_debug(&dir, &format!("hardware: ping_target={ping_target}"));
    let mb_board: Option<String> = tokio::task::spawn_blocking(hardware::detect_motherboard_name)
        .await
        .ok()
        .flatten();
    debug::log_debug(&dir, &format!("hardware: mb_board={mb_board:?}"));
    let model_name: String = tokio::task::spawn_blocking(hardware::detect_model_name)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    debug::log_debug(&dir, &format!("hardware: model_name={model_name}"));
    let system_brand: String = tokio::task::spawn_blocking(hardware::detect_system_brand)
        .await
        .unwrap_or_default();
    debug::log_debug(&dir, &format!("hardware: system_brand={system_brand}"));
    let gpu_name: String = tokio::task::spawn_blocking(hardware::detect_gpu_name)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    debug::log_debug(&dir, &format!("hardware: gpu_name={gpu_name}"));

    // Per-process GPU engine query — opened once and kept across ticks (PDH
    // utilisation counters need two samples spaced in time; our ~1 Hz cadence
    // supplies that). The LUID→adapter map rarely changes; refresh it lazily
    // only while it's still empty (e.g. DXGI not ready at startup).
    let gpu_engine_query = GpuEngineQuery::new(&dir);
    debug::log_debug(
        &dir,
        &format!("hardware: gpu_engine_query={}", gpu_engine_query.is_some()),
    );
    let mut gpu_luid_map = gpu_process::adapter_luid_map();
    debug::log_debug(
        &dir,
        &format!("hardware: gpu_adapters={}", gpu_luid_map.len()),
    );
    let mut last_luid_refresh = Instant::now();

    let mut sys = System::new();
    sys.refresh_cpu_all();
    let cpu_model = sys
        .cpus()
        .first()
        .map(|c| c.brand().to_string())
        .unwrap_or_default();
    let hostname = System::host_name().unwrap_or_else(|| "—".to_string());
    debug::log_debug(&dir, &format!("hardware: cpu_model={cpu_model}"));
    debug::log_debug(&dir, &format!("hardware: hostname={hostname}"));

    let mut disks = Disks::new_with_refreshed_list();
    let mut networks = Networks::new_with_refreshed_list();

    let mut last_net_instant = Instant::now();
    let mut last_ping: Option<(Instant, Option<f64>)> = None;
    let mut last_ping_wan: Option<(Instant, Option<f64>)> = None;
    let mut battery_poll = BatteryPoll::default();
    let mut battery_here_logged: Option<bool> = None;
    #[cfg(windows)]
    let mut fps_reader = tzt_fps::Reader::new();
    let mut last_prune_day: Option<u64> = None;
    let mut active_session_index = logging::ActiveSession::default();
    // Whether the last tick recorded — the CSV has a ping column.
    let mut recording = false;
    let mut first_tick_logged = false;
    let mut process_reader = process_list::ProcessReader::default();
    let mut process_usage = process_list::UsageTracker::default();
    let mut process_read_failed = false;
    // What the GPU panel last showed — a change is logged (#559).
    let mut gpu_shown: Option<lhm::GpuShown> = None;
    // ...at most 10 times an hour, in case a reading flaps (#563).
    let mut gpu_shown_limit = debug::LineLimit::new(10, 3600);
    let media_watcher = tzt_core::media::Watcher::new();
    // TZT_RIG_NO_NVML=1 in a development build: as on a PC with no NVIDIA
    // card, to try what Windows itself says about the card.
    let nvml = if cfg!(debug_assertions) && std::env::var_os("TZT_RIG_NO_NVML").is_some() {
        None
    } else {
        tzt_core::nvml::Nvml::load()
    };
    // What Windows gives with no driver and no vendor library: the
    // processor's power always, the card's temperature and fan when NVIDIA's
    // library is not there (AMD and Intel cards).
    let mut power_meter = crate::windows_sensors::PowerMeter::open();
    let card_sensors = if nvml.is_none() {
        crate::windows_sensors::CardSensors::open()
    } else {
        None
    };
    debug::append_debug_log(
        &dir,
        &format!(
            "windows sensors: power meter {}, card {}",
            if power_meter.is_some() { "found" } else { "none" },
            match (&nvml, &card_sensors) {
                (Some(_), _) => "from NVML",
                (None, Some(_)) => "from the display driver",
                (None, None) => "none",
            }
        ),
    );
    // The CPU's temperature and power through the PawnIO driver; tried
    // again now and then if it isn't there yet (installed later, or the app
    // started without admin rights).
    let mut cpu_driver = settings_arc.lock_safe().cpu_driver;
    let mut cpu_sensors = cpu_driver
        .then(tzt_core::cpu_sensors::CpuSensors::open)
        .flatten();
    let mut cpu_sensors_tried = Instant::now();
    debug::append_debug_log(
        &dir,
        if cpu_sensors.is_some() {
            "cpu sensors: reading through PawnIO"
        } else if !cpu_driver {
            "cpu sensors: the driver is turned off in settings"
        } else {
            "cpu sensors: PawnIO not available"
        },
    );
    if let Some(n) = &nvml {
        debug::append_debug_log(
            &dir,
            &format!(
                "nvml: reading {}",
                n.read()
                    .and_then(|r| r.name)
                    .unwrap_or_else(|| "an NVIDIA GPU".into())
            ),
        );
    }

    loop {
        let light = mode.get() == PollMode::Light;

        sys.refresh_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing().with_cpu_usage().with_frequency())
                .with_memory(MemoryRefreshKind::everything()),
        );
        // Every process in one call; kept in Light too, for the disk
        // read/write totals (#463).
        let procs = match process_reader.read() {
            Ok(list) => {
                if std::mem::take(&mut process_read_failed) {
                    debug::append_debug_log(&dir, "process list: read again");
                }
                process_usage.update(Instant::now(), sys.cpus().len(), &list)
            }
            Err(err) => {
                if !std::mem::replace(&mut process_read_failed, true) {
                    debug::log_warn(&dir, &format!("process list: {err}"));
                }
                Vec::new()
            }
        };

        let cpu_load = sys.global_cpu_usage() as u8;
        // global_cpu_info().frequency() returns 0 on Windows in sysinfo 0.30; use per-core average.
        let cpu_freq_mhz = {
            let cpus = sys.cpus();
            if cpus.is_empty() {
                0.0
            } else {
                cpus.iter().map(|c| c.frequency() as f64).sum::<f64>() / cpus.len() as f64
            }
        };
        let cpu_cores: Vec<u8> = sys.cpus().iter().map(|c| c.cpu_usage() as u8).collect();
        let uptime_secs = System::uptime();

        // Light mode skips the per-panel lists below.
        let mut processes: Vec<ProcessInfo> = if light {
            Vec::new()
        } else {
            procs
                .iter()
                .map(|p| ProcessInfo {
                    name: p.name.clone(),
                    cpu: p.cpu_pct,
                    mem_mb: p.working_set / 1_048_576,
                })
                .collect()
        };
        processes.sort_by(|a, b| {
            b.cpu
                .partial_cmp(&a.cpu)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        processes.truncate(8);

        // Per-process GPU engine usage. Cheap (~a few ms) at 1 Hz.
        let gpu_processes = if light {
            Vec::new()
        } else if let Some(query) = &gpu_engine_query {
            // Refresh periodically regardless of whether the map is already
            // non-empty — not just when it's still empty. DXGI enumeration at
            // startup can race a slower-initialising adapter (e.g. an iGPU
            // whose driver finishes registering after the dGPU's), so the very
            // first map can be short one real adapter without ever being fully
            // empty; a startup-only "still empty" retry would never notice and
            // that adapter's LUID would stay unattributed for the rest of the
            // session. A plain periodic re-enumeration also picks up adapters
            // that appear or disappear at runtime (eGPU hotplug, driver
            // restart).
            if last_luid_refresh.elapsed().as_secs() >= 30 {
                gpu_luid_map = gpu_process::adapter_luid_map();
                last_luid_refresh = Instant::now();
            }
            let proc_names: HashMap<u32, String> =
                procs.iter().map(|p| (p.pid, p.name.clone())).collect();
            let mut rows = query.sample(&proc_names, &gpu_luid_map);
            rows.truncate(8);
            rows
        } else {
            Vec::new()
        };

        // Kept in Light too: disk temperature alerts need the drive list.
        // Only each drive's space, as sysinfo 0.30's `refresh()` did: from
        // 0.33 `Disks::refresh` lists the volumes again and opens every
        // drive for its kind and I/O counters, each tick (#546).
        for disk in disks.list_mut() {
            disk.refresh_specifics(DiskRefreshKind::nothing().with_storage());
        }
        let mut disk_drives: Vec<DriveInfo> = disks
            .iter()
            .filter(|d| d.total_space() > 1_000_000_000)
            .map(|d| {
                let total = d.total_space();
                let used = total.saturating_sub(d.available_space());
                let pct = if total > 0 {
                    ((used as f64 / total as f64) * 100.0) as u8
                } else {
                    0
                };
                DriveInfo {
                    fs: d.mount_point().to_string_lossy().to_string(),
                    used,
                    total,
                    pct,
                    temp: None,
                    model: String::new(),
                    kind: tzt_core::stats::DiskKind::Unknown,
                }
            })
            .collect();

        let now = Instant::now();
        let elapsed = now.duration_since(last_net_instant).as_secs_f64().max(0.5);
        last_net_instant = now;

        // Bytes every process read / wrote since the last tick.
        let total_read_bytes: u64 = procs.iter().map(|p| p.read_bytes).sum();
        let total_write_bytes: u64 = procs.iter().map(|p| p.write_bytes).sum();
        let disk_read_mbps = total_read_bytes as f64 / elapsed / 1_048_576.0;
        let disk_write_mbps = total_write_bytes as f64 / elapsed / 1_048_576.0;
        networks.refresh(true);
        let mut best_iface = "--".to_string();
        let mut best_up = 0.0f64;
        let mut best_down = 0.0f64;
        for (name, data) in networks.iter().filter(|(n, _)| !is_filter_binding(n)) {
            let up = data.transmitted() as f64 * 8.0 / 1_000_000.0 / elapsed;
            let down = data.received() as f64 * 8.0 / 1_000_000.0 / elapsed;
            if up + down > best_up + best_down {
                best_up = up;
                best_down = down;
                best_iface = name.clone();
            }
        }

        let (want_ping, want_ping_wan) = pings_wanted(&settings_arc.lock_safe(), light, recording);
        let ping_ms = if !want_ping {
            None
        } else {
            let stale = last_ping
                .as_ref()
                .map(|(t, _)| t.elapsed().as_secs_f64() >= 5.0)
                .unwrap_or(true);
            if stale {
                let target = ping_target.clone();
                let measured =
                    tokio::task::spawn_blocking(move || hardware::sample_ping_ms(&target))
                        .await
                        .unwrap_or(None);
                last_ping = Some((Instant::now(), measured));
                measured
            } else {
                last_ping.as_ref().and_then(|(_, v)| *v)
            }
        };
        let ping_wan_ms = if !want_ping_wan {
            None
        } else {
            let stale = last_ping_wan
                .as_ref()
                .map(|(t, _)| t.elapsed().as_secs_f64() >= 5.0)
                .unwrap_or(true);
            if stale {
                let measured = tokio::task::spawn_blocking(|| hardware::sample_ping_ms("1.1.1.1"))
                    .await
                    .unwrap_or(None);
                last_ping_wan = Some((Instant::now(), measured));
                measured
            } else {
                last_ping_wan.as_ref().and_then(|(_, v)| *v)
            }
        };

        let (
            battery_present,
            battery_charge_pct,
            battery_charging,
            battery_time_mins,
            battery_power_w,
        ) = {
            let battery_here = hardware::system_battery_present();
            // Once, and on a change: whether WMI is asked about a battery at all.
            if battery_here_logged != Some(battery_here) {
                battery_here_logged = Some(battery_here);
                debug::log_debug(
                    &dir,
                    &format!(
                        "battery: system battery {} (GetSystemPowerStatus){}",
                        if battery_here { "present" } else { "absent" },
                        if battery_here {
                            "; WMI read every 10 s"
                        } else {
                            "; WMI not asked"
                        }
                    ),
                );
            }
            if battery_poll.is_stale(Instant::now(), battery_here) {
                let result = match tokio::task::spawn_blocking(hardware::sample_battery_wmi).await {
                    Ok(result) => result,
                    Err(err) => {
                        debug::log_warn(
                            &dir,
                            &format!("battery: sample_battery_wmi join error: {err}"),
                        );
                        None
                    }
                };
                if battery_poll.record(Instant::now(), result) {
                    match tokio::task::spawn_blocking(hardware::probe_wmi_status).await {
                        Ok(Err(err)) => debug::log_warn(
                            &dir,
                            &format!("battery: WMI probe failed after battery read miss: {err}"),
                        ),
                        Err(err) => debug::log_warn(
                            &dir,
                            &format!("battery: probe_wmi_status join error: {err}"),
                        ),
                        Ok(Ok(())) => {}
                    }
                }
            }
            match battery_poll.cached(battery_here) {
                Some((pct, charging, mins, w)) => (true, Some(pct), Some(charging), mins, w),
                None => (false, None, None, None, None),
            }
        };

        // The driver is used only while its switch is on: turned off, it
        // is let go of at once; turned on, it is opened at once.
        let driver_wanted = settings_arc.lock_safe().cpu_driver;
        if driver_wanted != cpu_driver {
            cpu_driver = driver_wanted;
            cpu_sensors = driver_wanted
                .then(tzt_core::cpu_sensors::CpuSensors::open)
                .flatten();
            cpu_sensors_tried = Instant::now();
        }
        if cpu_driver
            && cpu_sensors.is_none()
            && cpu_sensors_tried.elapsed() > Duration::from_secs(60)
        {
            cpu_sensors = tzt_core::cpu_sensors::CpuSensors::open();
            cpu_sensors_tried = Instant::now();
        }
        let mut lhm_data: Option<lhm::LhmData> = None;
        if let Some(c) = cpu_sensors.as_mut() {
            let r = c.read();
            if r.temp.is_some() || r.power.is_some() {
                let d = lhm_data.get_or_insert_with(Default::default);
                d.cpu_temp = r.temp;
                d.cpu_power = r.power;
            }
        }
        // Windows' own meter is the same counter, with no driver: it is
        // the power shown wherever the PC has one.
        if let Some(w) = power_meter.as_mut().and_then(|m| m.read()) {
            lhm_data.get_or_insert_with(Default::default).cpu_power = Some(w);
        }
        if let Some(reading) = nvml.as_ref().and_then(|n| n.read()) {
            fill_from_nvml(lhm_data.get_or_insert_with(Default::default), &reading);
        } else if let Some(card) = card_sensors.as_ref().and_then(|c| c.read()) {
            let d = lhm_data.get_or_insert_with(Default::default);
            d.gpu_temp = card.temp;
            d.gpu_fan = card.fan;
        }
        let lhm_connected = lhm_data.is_some();
        if let Some(data) = &lhm_data {
            let now = lhm::GpuShown::of(data);
            if let Some(change) = lhm::gpu_shown_change(gpu_shown.as_ref(), &now) {
                match gpu_shown_limit.check(debug::unix_now_secs()) {
                    debug::LineGate::Write => debug::append_debug_log(&dir, &change),
                    debug::LineGate::MuteUntil(until) => debug::append_debug_log(
                        &dir,
                        &format!(
                            "gpu: changes keep coming — next ones not logged until {}",
                            debug::fmt_local_timestamp(until)
                        ),
                    ),
                    debug::LineGate::Mute => {}
                }
            }
            gpu_shown = Some(now);
        }
        for drive in disk_drives.iter_mut() {
            let key = drive.fs.trim_end_matches(['\\', '/']).to_string();
            if let Some(model) = disk_model_map.get(&key) {
                drive.model = model.clone();
                drive.kind = disk_type_map
                    .get(model.as_str())
                    .copied()
                    .unwrap_or_default();
            }
        }

        if let Some(ref lhm) = lhm_data {
            for (i, drive) in disk_drives.iter_mut().enumerate() {
                let key = drive.fs.trim_end_matches(['\\', '/']).to_string();
                if let Some(model) = disk_model_map.get(&key) {
                    drive.temp = lhm_temp_for_model(model, &lhm.disk_temps);
                }
                if drive.temp.is_none() && !disk_model_map.contains_key(&key) {
                    drive.temp = lhm.disk_temps.get(i).map(|(_, t)| *t);
                }
            }
        }

        let (display_model_name, microphone_device, media_shown) = {
            let s = settings_arc.lock_safe();
            let name = if s.model_name.is_empty() {
                model_name.clone()
            } else {
                s.model_name.clone()
            };
            (
                name,
                s.microphone_device.clone(),
                s.visible_panels.iter().any(|p| p == "media"),
            )
        };
        // One cheap COM read per tick, so a mute made anywhere shows within
        // a second (#425).
        let microphone = microphone::current(microphone_device.as_deref()).map(|m| m.muted);
        // Its own thread reads; this only takes the latest. Not reading lets
        // that thread end, so nothing runs while the panel is hidden.
        let media = if media_shown && !light {
            media_watcher.latest()
        } else {
            None
        };

        #[cfg(windows)]
        // The frame-rate service measures only while it is asked to: asked
        // here only while a reading is on screen or being recorded.
        if pace() == Pace::Full {
            fps_reader.want();
        }
        let frames = fps_reader.foreground();
        // A development build can make up a game's frames, to look at the
        // overlay without one: TZT_RIG_FAKE_FPS.
        #[cfg(windows)]
        let frames = if cfg!(debug_assertions) && std::env::var_os("TZT_RIG_FAKE_FPS").is_some() {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let wave = ((n as f32) * 0.9).sin() * 0.5;
            let frame_ms = if n % 11 == 7 { 15.5 } else { 6.9 + wave };
            Some(tzt_fps::AppFrames {
                pid: 0,
                fps: 1000.0 / frame_ms,
                frame_ms,
                low_1pct: 97.0,
                last_frame_ms: 0,
            })
        } else {
            frames
        };
        #[cfg(not(windows))]
        let frames: Option<tzt_fps::AppFrames> = None;

        let stats = PollStats {
            fps: frames.map(|f| f.fps),
            frame_ms: frames.map(|f| f.frame_ms).filter(|m| *m > 0.0),
            fps_low: frames.map(|f| f.low_1pct).filter(|l| *l > 0.0),
            cpu_load,
            cpu_temp: lhm_data.as_ref().and_then(|l| l.cpu_temp),
            cpu_freq_mhz,
            cpu_power: lhm_data.as_ref().and_then(|l| l.cpu_power),
            cpu_cores,
            gpu_load: lhm_data.as_ref().and_then(|l| l.gpu_load),
            gpu_temp: lhm_data.as_ref().and_then(|l| l.gpu_temp),
            gpu_hotspot: lhm_data.as_ref().and_then(|l| l.gpu_hotspot),
            gpu_mem_temp: lhm_data.as_ref().and_then(|l| l.gpu_mem_temp),
            gpu_freq_mhz: lhm_data.as_ref().and_then(|l| l.gpu_freq),
            gpu_mem_freq_mhz: lhm_data.as_ref().and_then(|l| l.gpu_mem_freq),
            gpu_vram_used_mb: lhm_data.as_ref().and_then(|l| l.vram_used),
            gpu_vram_total_mb: lhm_data.as_ref().and_then(|l| l.vram_total),
            gpu_power: lhm_data.as_ref().and_then(|l| l.gpu_power),
            total_gpu_power: lhm_data.as_ref().and_then(|l| l.total_gpu_power),
            gpu_fan: lhm_data.as_ref().and_then(|l| l.gpu_fan),
            gpu_d3d_3d: lhm_data.as_ref().and_then(|l| l.gpu_d3d_3d),
            gpu_d3d_vdec: lhm_data.as_ref().and_then(|l| l.gpu_d3d_vdec),
            ram_used: sys.used_memory(),
            ram_total: sys.total_memory(),
            ram_spec: ram_spec.clone(),
            ram_details: ram_details.clone(),
            net_up_mbps: best_up,
            net_down_mbps: best_down,
            net_iface: best_iface,
            net_ping_ms: ping_ms,
            net_ping_wan_ms: ping_wan_ms,
            disk_read_mbps,
            disk_write_mbps,
            disk_drives,
            mb_fans: lhm_data
                .as_ref()
                .map(|l| l.mb_fans.clone())
                .unwrap_or_default(),
            mb_temps: lhm_data
                .as_ref()
                .map(|l| l.mb_temps.clone())
                .unwrap_or_default(),
            mb_voltages: lhm_data
                .as_ref()
                .map(|l| l.mb_voltages.clone())
                .unwrap_or_default(),
            mb_chip: lhm_data.as_ref().and_then(|l| l.mb_chip.clone()),
            mb_board: mb_board.clone(),
            battery_present,
            battery_charge_pct,
            battery_charging,
            battery_time_mins,
            battery_power_w,
            processes,
            gpu_processes,

            microphone,
            media,
            uptime_secs,
            hostname: hostname.clone(),
            cpu_model: cpu_model.clone(),
            model_name: display_model_name,
            system_brand: system_brand.clone(),
            gpu_name: lhm_data
                .as_ref()
                .and_then(|l| l.gpu_name.clone())
                .unwrap_or_else(|| gpu_name.clone()),
            ram_temp: lhm_data.as_ref().and_then(|l| l.ram_temp),
            gpu_devices: lhm_data
                .as_ref()
                .map(|l| l.gpu_devices.clone())
                .unwrap_or_default(),
            gpu_missing: lhm_data.as_ref().and_then(|l| l.gpu_missing.clone()),
            lhm_connected,
        };

        // Never block: the channel holds 4 samples and only empties when the
        // UI renders a frame. `send` used to wait here once it was full — a
        // main app parked in wallpaper mode stopped polling after 4 s and the
        // service dropped it for not reading (#299). A skipped sample is
        // replaced by the next one a second later.
        let _ = tx.try_send(stats.clone());
        crate::counters::count("sensors read");
        for f in ON_SAMPLE.lock_safe().iter() {
            f();
        }
        if !first_tick_logged {
            debug::append_debug_log(
                &dir,
                &format!("poll: first tick complete lhm_connected={lhm_connected}"),
            );
            first_tick_logged = true;
        }

        // Session recording — append to the active session's CSV, if any. The
        // active session lives in the on-disk index (not in-process state) so
        // both this app's poll loop and the separate `vanta-wallpaper` host's
        // poll loop pick up a tray-started recording, whichever one is currently
        // the active poller. In light mode the host is polling too, so it
        // records and this loop must not (that would duplicate every row).
        let active_session = if light {
            None
        } else {
            active_session_index.get(&dir)
        };
        recording = active_session.is_some();
        if let Some(session) = active_session {
            // The main app knows the profile from the control pipe; the
            // wallpaper host (no control pipe) takes the service's (#302).
            let profile = active_profile.lock_safe().clone();
            let payload = poll_stats_to_log_payload(&stats, profile);
            if let Err(e) = logging::append_stats_row(&payload, &dir, &session) {
                debug::log_error(&dir, &format!("logging: csv write error — {e}"));
            }
            let retention_days = settings_arc.lock_safe().log_retention_days;
            let today = logging::unix_now_secs() / 86400;
            if last_prune_day != Some(today) {
                logging::prune_old_sessions(&dir, retention_days);
                last_prune_day = Some(today);
            }
        }

        // As often as someone needs the readings, and not at all while
        // nobody does.
        match pace() {
            Pace::Full => tokio::time::sleep(Duration::from_secs(1)).await,
            Pace::Slow => {
                tokio::select! {
                    () = tokio::time::sleep(SLOW_EVERY) => {}
                    () = WAKE.notified() => {}
                }
            }
            Pace::Asleep => WAKE.notified().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_sensors_rest_unless_someone_needs_them() {
        // Nothing on screen, no alerts, no recording: nothing is read.
        assert_eq!(pace_for(None, false, false), Pace::Asleep);
        assert_eq!(pace_for(Some(60_000), false, false), Pace::Asleep);
        // Only the alerts: slowly.
        assert_eq!(pace_for(Some(60_000), false, true), Pace::Slow);
        // A reading drawn a moment ago, or a session recorded: every second.
        assert_eq!(pace_for(Some(900), false, false), Pace::Full);
        assert_eq!(pace_for(None, true, false), Pace::Full);
    }

    const READING: BatteryCache = (80, true, Some(90), Some(12.5));

    #[test]
    fn pings_only_for_someone_who_sees_them() {
        let mut s = settings::Settings::default();
        s.visible_panels = vec!["cpu".into(), "gpu".into()];
        s.overlay_enabled = false;
        s.overlay_metrics.clear();
        // Nobody shows a ping: none sent.
        assert_eq!(pings_wanted(&s, false, false), (false, false));
        // A recording writes the gateway ping to its CSV.
        assert_eq!(pings_wanted(&s, false, true), (true, false));

        // The Network panel shows both — but not this loop's in light mode.
        s.visible_panels.push("net".into());
        assert_eq!(pings_wanted(&s, false, false), (true, true));
        assert_eq!(pings_wanted(&s, true, false), (false, false));

        // The overlay's PING needs the gateway's, only while it shows.
        s.overlay_metrics = vec!["net_ping".into()];
        assert_eq!(pings_wanted(&s, true, false), (false, false));
        s.overlay_enabled = true;
        assert_eq!(pings_wanted(&s, true, false), (true, false));
    }

    #[test]
    fn filter_bindings_are_not_adapters() {
        for name in [
            "WiFi-Native WiFi Filter Driver-0000",
            "WiFi-WFP Native MAC Layer LightWeight Filter-0000",
            "Ethernet-QoS Packet Scheduler-0000",
            "Ethernet 2-Npcap Packet Driver (NPCAP)-0001",
        ] {
            assert!(is_filter_binding(name), "{name}");
        }
        for name in [
            "WiFi",
            "Ethernet",
            "Ethernet 2",
            "vEthernet (Default Switch)",
            "Wi-Fi",
        ] {
            assert!(!is_filter_binding(name), "{name}");
        }
    }

    #[test]
    fn battery_stale_before_first_read_only_when_there_is_one() {
        let poll = BatteryPoll::default();
        assert!(poll.is_stale(Instant::now(), true));
        // A desktop: WMI is never asked (#473).
        assert!(!poll.is_stale(Instant::now(), false));
    }

    #[test]
    fn battery_read_every_10s() {
        let t0 = Instant::now();
        let mut poll = BatteryPoll::default();
        poll.record(t0, Some(READING));
        assert!(!poll.is_stale(t0 + Duration::from_secs(9), true));
        assert!(poll.is_stale(t0 + BATTERY_TTL, true));
        assert_eq!(poll.cached(true), Some(READING));
    }

    #[test]
    fn a_one_off_miss_keeps_the_last_reading_and_retries_in_10s() {
        // Before #473 a miss was "no battery" for 60 s on a laptop.
        let t0 = Instant::now();
        let mut poll = BatteryPoll::default();
        poll.record(t0, Some(READING));
        poll.record(t0 + BATTERY_TTL, None);
        assert_eq!(poll.cached(true), Some(READING));
        assert!(!poll.is_stale(t0 + BATTERY_TTL + Duration::from_secs(9), true));
        assert!(poll.is_stale(t0 + BATTERY_TTL * 2, true));
    }

    #[test]
    fn nothing_shown_without_a_battery_or_before_the_first_reading() {
        let t0 = Instant::now();
        let mut poll = BatteryPoll::default();
        poll.record(t0, None);
        assert_eq!(poll.cached(true), None); // the panels would show 0 %
        poll.record(t0, Some(READING));
        assert_eq!(poll.cached(false), None); // the battery went away
    }

    #[test]
    fn probe_only_on_first_miss_of_a_run() {
        let t0 = Instant::now();
        let mut poll = BatteryPoll::default();
        assert!(poll.record(t0, None));
        assert!(!poll.record(t0 + BATTERY_TTL, None));
        assert!(!poll.record(t0 + BATTERY_TTL * 2, None));
    }

    #[test]
    fn probe_rearmed_after_battery_seen() {
        let t0 = Instant::now();
        let mut poll = BatteryPoll::default();
        assert!(poll.record(t0, None));
        assert!(!poll.record(t0, Some(READING)));
        assert!(poll.record(t0, None));
        assert!(!poll.record(t0, None));
    }
}
