//! `cargo xtask measure`: what VANTA's processes cost the PC, read from
//! Windows' own performance counters. Read only: nothing is changed.
//!
//! Every `--interval` seconds for `--minutes` it samples each process whose
//! name is in `--names`:
//! - CPU: % of one core, averaged by Windows over the interval;
//! - wake-ups/s: context switches of the process's threads per second;
//! - private bytes and working set;
//! - threads and handles;
//! - GPU: the busiest engine's utilisation (as Task Manager shows it) and
//!   dedicated GPU memory;
//! - disk writes: I/O write bytes per second.
//!
//! One CSV row per process per sample goes to `--out`, and a Markdown
//! summary is printed and saved beside it.
//!
//! The PC it runs on is someone's daily PC, so by default it first waits
//! until there has been no keyboard or mouse input for `--idle` minutes
//! (10) and no full-screen app is in front, and stops at the first input.
//! `--no-guard` skips both (for a lab VM).
//!
//! With `--frames` it counts the desktop compositor's frames instead (see
//! `frames.rs`).
//!
//! ```text
//! cargo xtask measure --label tray-only
//! cargo xtask measure --minutes 10 --interval 10 --names vanta,vanta-fps --label overlay
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DEFAULT_NAMES: &str = "vanta,vanta-capture,vanta-fps,vanta-guard,vanta-video";

const USAGE: &str = "\
usage: cargo xtask measure [--minutes M] [--interval S] [--label L]
                           [--names a,b,c] [--out file.csv] [--idle M] [--no-guard]
       cargo xtask measure --frames [--seconds S] [--label L] [--out file.csv]
                           [--idle M] [--no-guard] [--run <program> <arguments>...]";

#[derive(Debug, Clone, PartialEq)]
struct Options {
    minutes: f64,
    interval: u64,
    label: String,
    names: Vec<String>,
    out: Option<PathBuf>,
    idle_minutes: f64,
    guard: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            minutes: 10.0,
            interval: 10,
            label: "run".to_owned(),
            names: split_names(DEFAULT_NAMES),
            out: None,
            idle_minutes: 10.0,
            guard: true,
        }
    }
}

fn split_names(s: &str) -> Vec<String> {
    s.split(',')
        .map(|n| n.trim().trim_end_matches(".exe").to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .collect()
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut o = Self::default();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let mut value = |name: &str| {
                it.next()
                    .cloned()
                    .ok_or_else(|| format!("{name} needs a value\n{USAGE}"))
            };
            match a.as_str() {
                "--minutes" => {
                    o.minutes = value("--minutes")?
                        .parse()
                        .map_err(|_| format!("--minutes: not a number\n{USAGE}"))?;
                }
                "--interval" => {
                    o.interval = value("--interval")?
                        .parse()
                        .map_err(|_| format!("--interval: not a whole number\n{USAGE}"))?;
                }
                "--label" => o.label = value("--label")?,
                "--names" => o.names = split_names(&value("--names")?),
                "--out" => o.out = Some(PathBuf::from(value("--out")?)),
                "--idle" => {
                    o.idle_minutes = value("--idle")?
                        .parse()
                        .map_err(|_| format!("--idle: not a number\n{USAGE}"))?;
                }
                "--no-guard" => o.guard = false,
                other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
            }
        }
        if o.minutes.is_nan() || o.minutes <= 0.0 || o.interval == 0 || o.names.is_empty() {
            return Err(format!("nothing to measure\n{USAGE}"));
        }
        if o.label.is_empty()
            || !o
                .label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        {
            return Err("--label: letters, digits, '-', '_' and '.' only".to_owned());
        }
        Ok(o)
    }

    fn samples(&self) -> usize {
        ((self.minutes * 60.0 / self.interval as f64).round() as usize).max(1)
    }
}

/// One process at one sample.
#[derive(Debug, Clone, Default, PartialEq)]
struct Row {
    /// Which sample (0, 1, …).
    sample: usize,
    time: String,
    process: String,
    pid: u32,
    /// % of one core.
    cpu: f64,
    /// Context switches of its threads per second; no number when Windows'
    /// two lists of threads did not agree.
    wakeups: f64,
    private_mb: f64,
    working_set_mb: f64,
    threads: u32,
    handles: u32,
    /// The busiest GPU engine, %.
    gpu: f64,
    gpu_mb: f64,
    /// I/O write bytes per second.
    write_bps: f64,
}

const CSV_HEADER: &str = "time,label,process,pid,cpu_pct_one_core,wakeups_per_s,private_mb,working_set_mb,threads,handles,gpu_pct,gpu_dedicated_mb,write_bytes_per_s";

fn csv_line(label: &str, r: &Row) -> String {
    format!(
        "{},{},{},{},{:.3},{},{:.1},{:.1},{},{},{:.2},{:.1},{:.0}",
        r.time,
        label,
        r.process,
        r.pid,
        r.cpu,
        if r.wakeups.is_finite() {
            format!("{:.1}", r.wakeups)
        } else {
            String::new()
        },
        r.private_mb,
        r.working_set_mb,
        r.threads,
        r.handles,
        r.gpu,
        r.gpu_mb,
        r.write_bps
    )
}

/// "vanta#1" → "vanta": Windows tells same-named processes apart that way.
fn base_name(instance: &str) -> String {
    let name = instance.split('/').next().unwrap_or(instance);
    match name.rfind('#') {
        Some(i) if name[i + 1..].chars().all(|c| c.is_ascii_digit()) && i + 1 < name.len() => {
            name[..i].to_ascii_lowercase()
        }
        _ => name.to_ascii_lowercase(),
    }
}

/// The pid in a GPU counter's instance, "pid_1234_luid_…".
fn gpu_pid(instance: &str) -> Option<u32> {
    let rest = instance.strip_prefix("pid_")?;
    rest.split('_').next()?.parse().ok()
}

/// The engine type in a GPU engine instance, "…_engtype_3D".
fn gpu_engine(instance: &str) -> &str {
    instance
        .rfind("engtype_")
        .map_or("", |i| &instance[i + "engtype_".len()..])
}

/// The counter values one sample needs, each as (instance, value) in the
/// order Windows lists the instances.
#[derive(Debug, Default, Clone)]
struct Raw {
    ids: Vec<(String, f64)>,
    cpu: Vec<(String, f64)>,
    private: Vec<(String, f64)>,
    working_set: Vec<(String, f64)>,
    threads: Vec<(String, f64)>,
    handles: Vec<(String, f64)>,
    writes: Vec<(String, f64)>,
    thread_pids: Vec<(String, f64)>,
    switches: Vec<(String, f64)>,
    gpu_util: Vec<(String, f64)>,
    gpu_mem: Vec<(String, f64)>,
}

/// One sample's rows for the processes named in `names`. The counters of
/// one object list their instances in the same order, so the n-th value of
/// each belongs to the same process.
fn rows_of(raw: &Raw, names: &[String], sample: usize, time: &str) -> Vec<Row> {
    let n = raw.ids.len();
    let aligned = [
        &raw.cpu,
        &raw.private,
        &raw.working_set,
        &raw.threads,
        &raw.handles,
        &raw.writes,
    ]
    .iter()
    .all(|v| v.len() == n);
    if !aligned {
        return Vec::new();
    }
    // Wake-ups: every thread's context switches, added up per process.
    let mut switches: BTreeMap<u32, f64> = BTreeMap::new();
    let counted = raw.thread_pids.len() == raw.switches.len();
    if counted {
        for ((_, pid), (_, cs)) in raw.thread_pids.iter().zip(&raw.switches) {
            if pid.is_finite() && cs.is_finite() {
                *switches.entry(*pid as u32).or_default() += cs;
            }
        }
    }
    // GPU: per process, each engine type's use added up; the busiest counts.
    let mut engines: BTreeMap<(u32, String), f64> = BTreeMap::new();
    for (inst, v) in &raw.gpu_util {
        if let (Some(pid), true) = (gpu_pid(inst), v.is_finite()) {
            *engines
                .entry((pid, gpu_engine(inst).to_owned()))
                .or_default() += v;
        }
    }
    let mut gpu: BTreeMap<u32, f64> = BTreeMap::new();
    for ((pid, _), v) in engines {
        let e = gpu.entry(pid).or_default();
        *e = e.max(v);
    }
    let mut gpu_mem: BTreeMap<u32, f64> = BTreeMap::new();
    for (inst, v) in &raw.gpu_mem {
        if let (Some(pid), true) = (gpu_pid(inst), v.is_finite()) {
            *gpu_mem.entry(pid).or_default() += v;
        }
    }
    let mut rows = Vec::new();
    for i in 0..n {
        let process = base_name(&raw.ids[i].0);
        if !names.contains(&process) {
            continue;
        }
        let id = raw.ids[i].1;
        let cpu = raw.cpu[i].1;
        // A process that came or went mid-sample has no valid values.
        if !(id.is_finite() && id > 0.0 && cpu.is_finite() && raw.working_set[i].1.is_finite()) {
            continue;
        }
        let pid = id as u32;
        let mb = |v: f64| {
            if v.is_finite() {
                v / (1024.0 * 1024.0)
            } else {
                0.0
            }
        };
        let count = |v: f64| if v.is_finite() { v as u32 } else { 0 };
        rows.push(Row {
            sample,
            time: time.to_owned(),
            process,
            pid,
            cpu,
            wakeups: if counted {
                switches.get(&pid).copied().unwrap_or(0.0)
            } else {
                f64::NAN
            },
            private_mb: mb(raw.private[i].1),
            working_set_mb: mb(raw.working_set[i].1),
            threads: count(raw.threads[i].1),
            handles: count(raw.handles[i].1),
            gpu: gpu.get(&pid).copied().unwrap_or(0.0),
            gpu_mb: mb(gpu_mem.get(&pid).copied().unwrap_or(f64::NAN)),
            write_bps: if raw.writes[i].1.is_finite() {
                raw.writes[i].1
            } else {
                0.0
            },
        });
    }
    rows
}

/// Each sample's rows added up into one: the processes of one name, or all
/// of them. GPU is the busiest process's.
fn per_sample<'a>(rows: impl Iterator<Item = &'a Row>, name: &str) -> Vec<Row> {
    let mut by_sample: BTreeMap<usize, Row> = BTreeMap::new();
    for r in rows {
        let t = by_sample.entry(r.sample).or_insert_with(|| Row {
            sample: r.sample,
            time: r.time.clone(),
            process: name.to_owned(),
            ..Row::default()
        });
        t.cpu += r.cpu;
        t.wakeups += r.wakeups;
        t.private_mb += r.private_mb;
        t.working_set_mb += r.working_set_mb;
        t.threads += r.threads;
        t.handles += r.handles;
        t.gpu = t.gpu.max(r.gpu);
        t.gpu_mb += r.gpu_mb;
        t.write_bps += r.write_bps;
    }
    by_sample.into_values().collect()
}

/// The Markdown summary: one line per process name and one for all of
/// them together (per sample, added up).
fn summary(label: &str, interval: u64, rows: &[Row]) -> String {
    let mut names: Vec<&str> = rows.iter().map(|r| r.process.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let mut out = String::new();
    out.push_str(&format!(
        "| {label} | samples | CPU avg % | CPU max % | wake-ups/s avg | private MB min–max | working set MB max | GPU avg % | GPU max % | GPU MB max | disk writes MB | threads | handles (drift) |\n"
    ));
    out.push_str("|---|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    let line = |name: &str, g: &[Row]| -> String {
        let n = g.len().max(1) as f64;
        let avg = |f: &dyn Fn(&Row) -> f64| g.iter().map(f).sum::<f64>() / n;
        let max = |f: &dyn Fn(&Row) -> f64| g.iter().map(f).fold(0.0_f64, f64::max);
        let min = |f: &dyn Fn(&Row) -> f64| g.iter().map(f).fold(f64::INFINITY, f64::min);
        let written: f64 =
            g.iter().map(|r| r.write_bps * interval as f64).sum::<f64>() / (1024.0 * 1024.0);
        // Of the samples it is known for.
        let woken: Vec<f64> = g
            .iter()
            .map(|r| r.wakeups)
            .filter(|w| w.is_finite())
            .collect();
        let wakeups = if woken.is_empty() {
            "not known".to_owned()
        } else {
            format!("{:.1}", woken.iter().sum::<f64>() / woken.len() as f64)
        };
        let (first, last) = (g.first(), g.last());
        let drift = match (first, last) {
            (Some(f), Some(l)) => i64::from(l.handles) - i64::from(f.handles),
            _ => 0,
        };
        format!(
            "| {name} | {} | {:.2} | {:.1} | {wakeups} | {:.1}–{:.1} | {:.1} | {:.2} | {:.1} | {:.1} | {:.2} | {} | {} ({drift:+}) |\n",
            g.len(),
            avg(&|r| r.cpu),
            max(&|r| r.cpu),
            if g.is_empty() { 0.0 } else { min(&|r| r.private_mb) },
            max(&|r| r.private_mb),
            max(&|r| r.working_set_mb),
            avg(&|r| r.gpu),
            max(&|r| r.gpu),
            max(&|r| r.gpu_mb),
            written,
            last.map_or(0, |r| r.threads),
            last.map_or(0, |r| r.handles),
        )
    };
    for name in &names {
        let g = per_sample(rows.iter().filter(|r| r.process == *name), name);
        out.push_str(&line(name, &g));
    }
    if names.len() > 1 {
        // All of VANTA at once.
        out.push_str(&line("all", &per_sample(rows.iter(), "all")));
    }
    out
}

pub fn task_measure(args: &[String]) -> Result<(), String> {
    // `--frames` before the program `--run` starts.
    if args
        .iter()
        .take_while(|a| *a != "--run")
        .any(|a| a == "--frames")
    {
        return crate::frames::task_frames(args);
    }
    let o = Options::parse(args)?;
    #[cfg(not(windows))]
    {
        let _ = o;
        Err("measure reads Windows' performance counters: Windows only".to_owned())
    }
    #[cfg(windows)]
    run(&o)
}

#[cfg(windows)]
fn run(o: &Options) -> Result<(), String> {
    let stamp = win::now_stamp();
    let out = o.out.clone().unwrap_or_else(|| {
        crate::project_root()
            .join("_dev")
            .join("perf")
            .join(format!("{}-{}.csv", o.label, stamp))
    });
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    if o.guard {
        win::wait_until_idle(o.idle_minutes);
    }
    let count = o.samples();
    println!(
        "measuring {} every {} s for {:.1} min ({} samples) -> {}",
        o.names.join(","),
        o.interval,
        count as f64 * o.interval as f64 / 60.0,
        count,
        out.display()
    );
    let query = win::Query::new()?;
    query.collect()?;
    let started_input = win::last_input_tick();
    let mut rows = Vec::new();
    let mut csv = String::from(CSV_HEADER);
    csv.push('\n');
    let mut stopped = None;
    'samples: for k in 0..count {
        let until = Instant::now() + Duration::from_secs(o.interval);
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(250));
            if o.guard && win::last_input_tick() != started_input {
                stopped = Some(k);
                break 'samples;
            }
        }
        query.collect()?;
        let time = win::now_clock();
        for r in rows_of(&query.raw(), &o.names, k, &time) {
            csv.push_str(&csv_line(&o.label, &r));
            csv.push('\n');
            rows.push(r);
        }
        // Written after every sample: a stopped run keeps what it had.
        std::fs::write(&out, &csv).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    if rows.is_empty() && stopped.is_none() {
        return Err(format!(
            "no process named {} was seen: nothing was measured",
            o.names.join(", ")
        ));
    }
    let table = summary(&o.label, o.interval, &rows);
    let md = out.with_extension("md");
    let mut note = match stopped {
        Some(k) => format!("stopped at user input after {k} of {count} samples\n\n"),
        None => format!("{count} samples every {} s\n\n", o.interval),
    };
    let unseen: Vec<&str> = o
        .names
        .iter()
        .map(String::as_str)
        .filter(|n| !rows.iter().any(|r| r.process == *n))
        .collect();
    if !unseen.is_empty() {
        note.push_str(&format!("not running: {}\n\n", unseen.join(", ")));
    }
    std::fs::write(&md, format!("{note}{table}")).map_err(|e| format!("{}: {e}", md.display()))?;
    println!("\n{note}{table}");
    println!("CSV: {}\nsummary: {}", out.display(), md.display());
    match stopped {
        Some(_) => Err("stopped: someone used the PC".to_owned()),
        None => Ok(()),
    }
}

/// What `measure --frames` shares: the clock and the guard.
#[cfg(windows)]
pub(crate) use win::{last_input_tick, now_stamp, wait_until_idle};

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use super::Raw;
    use std::time::Duration;
    use windows::core::PCWSTR;
    use windows::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT,
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    };

    /// `PDH_FMT_NOCAP100`: % Processor Time goes past 100 on several cores.
    const NOCAP100: u32 = 0x8000;

    const PATHS: [&str; 11] = [
        r"\Process(*)\ID Process",
        r"\Process(*)\% Processor Time",
        r"\Process(*)\Private Bytes",
        r"\Process(*)\Working Set",
        r"\Process(*)\Thread Count",
        r"\Process(*)\Handle Count",
        r"\Process(*)\IO Write Bytes/sec",
        r"\Thread(*)\ID Process",
        r"\Thread(*)\Context Switches/sec",
        r"\GPU Engine(*)\Utilization Percentage",
        r"\GPU Process Memory(*)\Dedicated Usage",
    ];
    /// The GPU objects are missing on a PC without a GPU driver (a VM).
    const OPTIONAL_FROM: usize = 9;

    pub struct Query {
        query: PDH_HQUERY,
        counters: Vec<Option<PDH_HCOUNTER>>,
    }

    impl Query {
        pub fn new() -> Result<Self, String> {
            let mut query = PDH_HQUERY::default();
            // SAFETY: `query` is a valid place for the handle.
            let s = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
            if s != 0 {
                return Err(format!("PdhOpenQuery failed: 0x{s:08X}"));
            }
            let mut q = Self {
                query,
                counters: Vec::new(),
            };
            for (i, path) in PATHS.iter().enumerate() {
                let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
                let mut counter = PDH_HCOUNTER::default();
                // SAFETY: the path is NUL-terminated and lives through the
                // call; `counter` is a valid place for the handle.
                let s = unsafe {
                    PdhAddEnglishCounterW(q.query, PCWSTR(wide.as_ptr()), 0, &mut counter)
                };
                if s == 0 {
                    q.counters.push(Some(counter));
                } else if i >= OPTIONAL_FROM {
                    println!("note: {path} is not available here (0x{s:08X})");
                    q.counters.push(None);
                } else {
                    return Err(format!("counter {path}: 0x{s:08X}"));
                }
            }
            Ok(q)
        }

        pub fn collect(&self) -> Result<(), String> {
            // SAFETY: the query handle is open until `drop`.
            let s = unsafe { PdhCollectQueryData(self.query) };
            if s != 0 {
                return Err(format!("PdhCollectQueryData failed: 0x{s:08X}"));
            }
            Ok(())
        }

        /// Every instance of counter `i` with its value (NaN when Windows had
        /// no valid value for it), in Windows' order.
        fn values(&self, i: usize) -> Vec<(String, f64)> {
            let Some(Some(counter)) = self.counters.get(i).copied() else {
                return Vec::new();
            };
            let format = PDH_FMT(PDH_FMT_DOUBLE.0 | NOCAP100);
            let mut size = 0u32;
            let mut count = 0u32;
            // SAFETY: without a buffer PDH only reports the size it needs.
            let s = unsafe {
                PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, None)
            };
            if s != PDH_MORE_DATA || size == 0 {
                return Vec::new();
            }
            // u64s keep the items 8-byte aligned.
            let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
            let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            // SAFETY: the buffer is as large as PDH asked for and aligned for
            // the items it writes.
            let s = unsafe {
                PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, Some(items))
            };
            if s != 0 {
                return Vec::new();
            }
            (0..count as usize)
                .map(|k| {
                    // SAFETY: PDH wrote `count` items; their names point into
                    // the same buffer, which lives until this function ends.
                    let item = unsafe { &*items.add(k) };
                    // SAFETY: as above, a NUL-terminated name in the buffer.
                    let name = unsafe { item.szName.to_string() }.unwrap_or_default();
                    let status = item.FmtValue.CStatus;
                    let valid = status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA;
                    // SAFETY: PDH_FMT_DOUBLE fills the double of the union.
                    let v = unsafe { item.FmtValue.Anonymous.doubleValue };
                    (name, if valid { v } else { f64::NAN })
                })
                .collect()
        }

        pub fn raw(&self) -> Raw {
            Raw {
                ids: self.values(0),
                cpu: self.values(1),
                private: self.values(2),
                working_set: self.values(3),
                threads: self.values(4),
                handles: self.values(5),
                writes: self.values(6),
                thread_pids: self.values(7),
                switches: self.values(8),
                gpu_util: self.values(9),
                gpu_mem: self.values(10),
            }
        }
    }

    impl Drop for Query {
        fn drop(&mut self) {
            // SAFETY: the query was opened in `new` and is closed once.
            let _ = unsafe { PdhCloseQuery(self.query) };
        }
    }

    /// The tick count of the last keyboard or mouse input in this session.
    pub fn last_input_tick() -> u32 {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        // SAFETY: `info` is sized as the call requires.
        unsafe {
            let _ = GetLastInputInfo(&mut info);
        }
        info.dwTime
    }

    /// Seconds since the last keyboard or mouse input.
    fn idle_secs() -> f64 {
        use windows::Win32::System::SystemInformation::GetTickCount;
        // SAFETY: no arguments.
        let now = unsafe { GetTickCount() };
        f64::from(now.wrapping_sub(last_input_tick())) / 1000.0
    }

    /// Whether a full-screen program (a game, a presentation, a video) is
    /// in front, as Windows itself decides it for notifications.
    fn full_screen() -> bool {
        use windows::Win32::UI::Shell::{
            SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
            QUNS_RUNNING_D3D_FULL_SCREEN,
        };
        // SAFETY: no arguments.
        unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| {
            s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE
        })
    }

    /// Returns once nobody has touched the PC for `minutes` and no
    /// full-screen program is in front.
    pub fn wait_until_idle(minutes: f64) {
        let need = minutes * 60.0;
        let mut said = None::<std::time::Instant>;
        loop {
            let idle = idle_secs();
            let busy = full_screen();
            if idle >= need && !busy {
                return;
            }
            if said.is_none_or(|t| t.elapsed() >= Duration::from_secs(300)) {
                println!(
                    "waiting for the PC to be idle: {idle:.0} s of {need:.0} s{}",
                    if busy {
                        ", a full-screen program is in front"
                    } else {
                        ""
                    }
                );
                said = Some(std::time::Instant::now());
            }
            let wait = if busy {
                30.0
            } else {
                (need - idle).clamp(1.0, 30.0)
            };
            std::thread::sleep(Duration::from_secs_f64(wait));
        }
    }

    fn local() -> windows::Win32::Foundation::SYSTEMTIME {
        use windows::Win32::System::SystemInformation::GetLocalTime;
        // SAFETY: no arguments.
        unsafe { GetLocalTime() }
    }

    /// "20261210-021500", for file names.
    pub fn now_stamp() -> String {
        let t = local();
        format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    }

    /// "02:15:00", for the rows.
    pub fn now_clock() -> String {
        let t = local();
        format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn defaults_are_ten_minutes_every_ten_seconds_under_the_guard() {
        let o = Options::parse(&[]).unwrap();
        assert_eq!(o.samples(), 60);
        assert!(o.guard);
        assert!(o.names.contains(&"vanta".to_owned()));
    }

    #[test]
    fn arguments_are_read() {
        let o = Options::parse(&s(&[
            "--minutes",
            "1",
            "--interval",
            "5",
            "--label",
            "tray-only",
            "--names",
            "Vanta.exe, vanta-fps",
            "--no-guard",
        ]))
        .unwrap();
        assert_eq!(o.samples(), 12);
        assert_eq!(o.label, "tray-only");
        assert_eq!(o.names, s(&["vanta", "vanta-fps"]));
        assert!(!o.guard);
    }

    #[test]
    fn bad_arguments_are_refused() {
        assert!(Options::parse(&s(&["--minutes"])).is_err());
        assert!(Options::parse(&s(&["--interval", "0"])).is_err());
        assert!(Options::parse(&s(&["--label", "a b"])).is_err());
        assert!(Options::parse(&s(&["--what"])).is_err());
    }

    #[test]
    fn instance_names_lose_their_index() {
        assert_eq!(base_name("vanta"), "vanta");
        assert_eq!(base_name("vanta#1"), "vanta");
        assert_eq!(base_name("VANTA-fps#12"), "vanta-fps");
        assert_eq!(base_name("vanta/3"), "vanta");
        assert_eq!(base_name("odd#name"), "odd#name");
    }

    #[test]
    fn gpu_instances_are_read() {
        let inst = "pid_4242_luid_0x00000000_0x0000D1B5_phys_0_eng_0_engtype_3D";
        assert_eq!(gpu_pid(inst), Some(4242));
        assert_eq!(gpu_engine(inst), "3D");
        assert_eq!(gpu_pid("luid_0x0"), None);
    }

    fn raw_with_two_processes() -> Raw {
        let p = |v: [f64; 3]| -> Vec<(String, f64)> {
            vec![
                ("vanta".to_owned(), v[0]),
                ("explorer".to_owned(), v[1]),
                ("vanta-fps".to_owned(), v[2]),
            ]
        };
        Raw {
            ids: p([10.0, 20.0, 30.0]),
            cpu: p([1.5, 50.0, 0.25]),
            private: p([20.0 * 1048576.0, 1.0, 4.0 * 1048576.0]),
            working_set: p([40.0 * 1048576.0, 1.0, 8.0 * 1048576.0]),
            threads: p([12.0, 1.0, 3.0]),
            handles: p([300.0, 1.0, 90.0]),
            writes: p([0.0, 9.0, 512.0]),
            thread_pids: vec![
                ("vanta/0".to_owned(), 10.0),
                ("vanta/1".to_owned(), 10.0),
                ("explorer/0".to_owned(), 20.0),
                ("vanta-fps/0".to_owned(), 30.0),
            ],
            switches: vec![
                ("vanta/0".to_owned(), 2.0),
                ("vanta/1".to_owned(), 3.0),
                ("explorer/0".to_owned(), 99.0),
                ("vanta-fps/0".to_owned(), 1.0),
            ],
            gpu_util: vec![
                (
                    "pid_10_luid_0x0_0x1_phys_0_eng_0_engtype_3D".to_owned(),
                    0.5,
                ),
                (
                    "pid_10_luid_0x0_0x1_phys_0_eng_1_engtype_3D".to_owned(),
                    0.25,
                ),
                (
                    "pid_10_luid_0x0_0x1_phys_0_eng_2_engtype_Copy".to_owned(),
                    0.5,
                ),
                (
                    "pid_20_luid_0x0_0x1_phys_0_eng_0_engtype_3D".to_owned(),
                    40.0,
                ),
            ],
            gpu_mem: vec![("pid_10_luid_0x0_0x1_phys_0".to_owned(), 64.0 * 1048576.0)],
        }
    }

    #[test]
    fn a_sample_keeps_only_the_named_processes_with_their_numbers() {
        let rows = rows_of(
            &raw_with_two_processes(),
            &s(&["vanta", "vanta-fps"]),
            0,
            "02:00:00",
        );
        assert_eq!(rows.len(), 2);
        let app = &rows[0];
        assert_eq!((app.process.as_str(), app.pid), ("vanta", 10));
        assert_eq!(app.cpu, 1.5);
        assert_eq!(app.wakeups, 5.0);
        assert_eq!(app.private_mb, 20.0);
        assert_eq!(app.working_set_mb, 40.0);
        assert_eq!((app.threads, app.handles), (12, 300));
        // The busiest engine type (3D: 0.75), not all engines added up.
        assert_eq!(app.gpu, 0.75);
        assert_eq!(app.gpu_mb, 64.0);
        let fps = &rows[1];
        assert_eq!(
            (fps.process.as_str(), fps.wakeups, fps.write_bps),
            ("vanta-fps", 1.0, 512.0)
        );
        assert_eq!(fps.gpu_mb, 0.0);
    }

    #[test]
    fn a_process_without_valid_values_is_left_out() {
        let mut raw = raw_with_two_processes();
        raw.cpu[0].1 = f64::NAN;
        let rows = rows_of(&raw, &s(&["vanta"]), 0, "t");
        assert!(rows.is_empty());
    }

    #[test]
    fn counters_that_disagree_on_the_instances_give_no_rows() {
        let mut raw = raw_with_two_processes();
        raw.handles.pop();
        assert!(rows_of(&raw, &s(&["vanta"]), 0, "t").is_empty());
    }

    /// Windows' two lists of threads disagree: the wake-ups are not known,
    /// which is not none.
    #[test]
    fn wake_ups_that_cannot_be_counted_are_not_said_to_be_none() {
        let mut raw = raw_with_two_processes();
        raw.switches.pop();
        let mut rows = rows_of(&raw, &s(&["vanta"]), 0, "t1");
        assert!(rows[0].wakeups.is_nan());
        assert!(csv_line("x", &rows[0]).contains(",1.500,,20.0,"));
        let table = summary("x", 10, &rows);
        assert!(table.contains("| 1.5 | not known | 20.0"), "{table}");
        // Known in another sample: that one's.
        rows.extend(rows_of(&raw_with_two_processes(), &s(&["vanta"]), 1, "t2"));
        let table = summary("x", 10, &rows);
        assert!(table.contains("| 1.5 | 5.0 | 20.0"), "{table}");
    }

    #[test]
    fn the_summary_has_a_line_per_process_and_one_for_all() {
        let raw = raw_with_two_processes();
        let mut rows = rows_of(&raw, &s(&["vanta", "vanta-fps"]), 0, "t1");
        rows.extend(rows_of(&raw, &s(&["vanta", "vanta-fps"]), 1, "t2"));
        let table = summary("tray-only", 10, &rows);
        let lines: Vec<&str> = table.lines().collect();
        assert_eq!(lines.len(), 5, "{table}");
        assert!(
            lines[2].starts_with("| vanta | 2 | 1.50 | 1.5 | 5.0 | 20.0–20.0 |"),
            "{}",
            lines[2]
        );
        // vanta-fps writes 512 B/s: 2 samples × 10 s.
        assert!(lines[3].contains("| 0.01 |"), "{}", lines[3]);
        assert!(lines[4].starts_with("| all | 2 | 1.75 |"), "{}", lines[4]);
    }

    #[test]
    fn two_processes_of_one_name_are_added_up_per_sample() {
        let mut raw = raw_with_two_processes();
        raw.ids[1] = ("vanta#1".to_owned(), 20.0);
        let rows = rows_of(&raw, &s(&["vanta"]), 0, "t");
        assert_eq!(rows.len(), 2);
        let table = summary("x", 10, &rows);
        assert_eq!(table.lines().count(), 3, "{table}");
        assert!(
            table
                .lines()
                .nth(2)
                .is_some_and(|l| l.starts_with("| vanta | 1 | 51.50 |")),
            "{table}"
        );
    }
}
