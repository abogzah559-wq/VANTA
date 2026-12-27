//! `cargo xtask measure --frames`: whether what moves on screen moves at
//! the display's refresh. Read only: nothing is changed.
//!
//! It runs `--run`'s program (or waits `--seconds`) and meanwhile:
//! - waits on each frame the desktop compositor makes (`DwmFlush`) and
//!   reads `DwmGetCompositionTimingInfo` after it: the refresh the frame
//!   was made for, and the compositor's own counts of frames it dropped,
//!   missed or showed late;
//! - when the program names an area of the main display (a line `frames:
//!   area <x> <y> <width> <height>`, desktop pixels), follows the main
//!   display's frames through Desktop Duplication and notes for each
//!   whether its changes touch that area. Only where the picture changed
//!   is read, never the picture itself.
//!
//! The span judged is between the lines `frames: start` and `frames: stop`
//! the program prints (all of it when it prints neither). What the program
//! shows in the area moves the whole time, so there every refresh must
//! change the area: a refresh that leaves it as it was is a dropped frame,
//! those before the first change ([`STARTS`] aside) and after the last
//! ([`ENDS`] aside) too.
//! Without an area, a refresh with no new frame of the whole desktop is
//! one (anything else that moves on the desktop hides drops then).
//!
//! One CSV row per frame goes to `--out`, and a Markdown summary is printed
//! and saved beside it; `--judge <csv>` judges a run's rows again (its
//! span, as the run marked it) and writes its summary again. As `measure`, it first waits until nobody has
//! touched the PC for `--idle` minutes (10) and no full-screen program is
//! in front, and stops at the first input; `--no-guard` skips both (for a
//! lab VM).
//!
//! ```text
//! cargo xtask measure --frames --label long-list --run target\debug\deps\ui_gallery-….exe the_long_list_scrolls_for_the_frame_count --exact --ignored --nocapture
//! ```

use std::path::PathBuf;

const USAGE: &str = "\
usage: cargo xtask measure --frames [--seconds S] [--label L] [--out file.csv]
                           [--idle M] [--no-guard] [--area X Y W H]
                           [--run <program> <arguments>...]
       cargo xtask measure --frames --judge <run.csv>";

#[derive(Debug, Clone, PartialEq)]
struct Options {
    seconds: f64,
    label: String,
    out: Option<PathBuf>,
    idle_minutes: f64,
    guard: bool,
    /// The area of the main display that must change (left, top, right,
    /// bottom; desktop pixels), when not named by the program.
    area: Option<[i32; 4]>,
    /// The program that moves what is measured, and its arguments.
    run: Vec<String>,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut o = Self {
            seconds: 10.0,
            label: "frames".to_owned(),
            out: None,
            idle_minutes: 10.0,
            guard: true,
            area: None,
            run: Vec::new(),
        };
        let mut i = 0;
        while i < args.len() {
            let arg = args[i].as_str();
            let mut value = |name: &str| {
                i += 1;
                args.get(i)
                    .cloned()
                    .ok_or_else(|| format!("{name} needs a value\n{USAGE}"))
            };
            match arg {
                "--frames" => {}
                "--seconds" => {
                    o.seconds = value("--seconds")?
                        .parse()
                        .map_err(|_| format!("--seconds: not a number\n{USAGE}"))?;
                }
                "--label" => o.label = value("--label")?,
                "--out" => o.out = Some(PathBuf::from(value("--out")?)),
                "--idle" => {
                    o.idle_minutes = value("--idle")?
                        .parse()
                        .map_err(|_| format!("--idle: not a number\n{USAGE}"))?;
                }
                "--no-guard" => o.guard = false,
                "--area" => {
                    let parts: Vec<String> =
                        (0..4).map(|_| value("--area")).collect::<Result<_, _>>()?;
                    o.area = Some(
                        area_of(&format!("frames: area {}", parts.join(" ")))
                            .ok_or_else(|| format!("--area: x y width height\n{USAGE}"))?,
                    );
                }
                "--run" => {
                    o.run = args[i + 1..].to_vec();
                    if o.run.is_empty() {
                        return Err(format!("--run needs a program\n{USAGE}"));
                    }
                    break;
                }
                other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
            }
            i += 1;
        }
        if o.seconds.is_nan() || o.seconds <= 0.0 {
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
}

/// A frame the compositor made.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame {
    /// Seconds from the start.
    at: f64,
    /// The refresh it was made for.
    refresh: u64,
    /// The compositor's own counts so far.
    dropped: u64,
    missed: u64,
    late: u64,
}

/// A frame of the main display (Desktop Duplication), the area's part.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Change {
    /// Seconds from the start, when the frame was shown.
    at: f64,
    /// Frames shown since the one before that the counter saw only as
    /// one (their changes together).
    together: u32,
    /// Whether its changes touch the area.
    touches: bool,
}

/// What the area's changes in a span say.
#[derive(Debug, Clone, Default, PartialEq)]
struct AreaVerdict {
    /// Frames that changed the area.
    changes: usize,
    /// Refreshes between them, and at the span's ends, that left the area
    /// as it was.
    skipped: u64,
    /// The most refreshes from one change of the area to the next.
    longest: u64,
    /// Changes the counter saw together with others (it can tell nothing
    /// of the refreshes between them).
    together: usize,
}

impl AreaVerdict {
    fn smooth(&self) -> bool {
        self.changes >= 2 && self.skipped == 0 && self.together == 0
    }
}

/// The area's changes among `changes` (one span), each placed in the
/// refresh it came in; `refreshes` are when they start (seconds, in
/// order). A refresh between the first change and the last in which no
/// frame changed the area left it as it was. Placed, not measured from
/// the change before: the counter reads a frame a little after it shows,
/// later for some than for others, so two in a row can come further apart
/// than a refresh when none was dropped (the next comes as much sooner).
fn judge_area(changes: &[Change], refreshes: &[f64]) -> AreaVerdict {
    let touching: Vec<&Change> = changes.iter().filter(|c| c.touches).collect();
    let mut v = AreaVerdict {
        changes: touching.len(),
        together: touching.iter().filter(|c| c.together > 1).count(),
        ..AreaVerdict::default()
    };
    let mut slots: Vec<usize> = touching
        .iter()
        .map(|c| refreshes.partition_point(|&r| r <= c.at))
        .collect();
    slots.dedup();
    for w in slots.windows(2) {
        let gap = (w[1] - w[0]) as u64;
        v.skipped += gap.saturating_sub(1);
        v.longest = v.longest.max(gap);
    }
    v
}

/// When the refreshes of a span start: the compositor's frames, when its
/// clock keeps the main display's rate; else a refresh every `1 / hz` from
/// half of one before the first change to the last.
fn refreshes(frames: &[Frame], changes: &[Change], same_rate: bool, hz: f64) -> Vec<f64> {
    if same_rate {
        return frames.iter().map(|f| f.at).collect();
    }
    let touching: Vec<f64> = changes.iter().filter(|c| c.touches).map(|c| c.at).collect();
    let (Some(&first), Some(&last)) = (touching.first(), touching.last()) else {
        return Vec::new();
    };
    if hz <= 0.0 {
        return Vec::new();
    }
    let start = first - 0.5 / hz;
    let n = ((last - start) * hz).ceil() as usize + 1;
    (0..n).map(|i| start + i as f64 / hz).collect()
}

/// The refreshes from the start mark to the first change that are no drops:
/// what the program starts then is on the screen a frame or two later, and
/// on a fast display after [`LAID_OUT`] seconds of them.
const STARTS: u64 = 2;
/// What the program's own thread may take for the first step.
const LAID_OUT: f64 = 0.02;
/// And from the last change to the stop mark: the refresh the program says
/// it in is not over.
const ENDS: u64 = 1;

/// A run inside its span.
#[derive(Debug, Default)]
struct Run {
    frames: Vec<Frame>,
    /// The main display's frames, when an area was followed.
    changes: Option<Vec<Change>>,
    /// The marks the program printed, if it did.
    start: Option<f64>,
    stop: Option<f64>,
    /// The main display's own rate, where it is known.
    display_hz: Option<f64>,
}

impl Run {
    /// What it says: the compositor's frames, at `hz`, and the area's
    /// changes.
    fn judged(&self, hz: f64) -> (Verdict, Option<AreaVerdict>) {
        let mut v = judge(&self.frames);
        let (first, last) = (self.frames.first(), self.frames.last());
        v.skipped += self.ends(first.map(|f| f.at), last.map(|f| f.at), hz);
        let own = self.display_hz.unwrap_or(hz);
        let area = self.changes.as_ref().map(|changes| {
            let grid = refreshes(&self.frames, changes, (own - hz).abs() <= 0.5, own);
            let mut a = judge_area(changes, &grid);
            let mut touching = changes.iter().filter(|c| c.touches).map(|c| c.at);
            let first = touching.next();
            a.skipped += self.ends(first, touching.next_back().or(first), own);
            a
        });
        (v, area)
    }

    /// The refreshes at the span's marked ends with nothing new, whose
    /// first and last news came at `first` and `last`.
    fn ends(&self, first: Option<f64>, last: Option<f64>, hz: f64) -> u64 {
        let between = |from: Option<f64>, to: Option<f64>, less: u64| match (from, to) {
            (Some(from), Some(to)) => (((to - from) * hz).max(0.0) as u64).saturating_sub(less),
            _ => 0,
        };
        let starts = STARTS.max((LAID_OUT * hz) as u64);
        between(self.start, first, starts) + between(last, self.stop, ENDS)
    }
}

/// The changes between `start` and `stop` (seconds; none: the ends).
fn span_changes(changes: &[Change], start: Option<f64>, stop: Option<f64>) -> Vec<Change> {
    changes
        .iter()
        .filter(|c| start.is_none_or(|s| c.at >= s) && stop.is_none_or(|s| c.at <= s))
        .copied()
        .collect()
}

/// Whether two rectangles (left, top, right, bottom) overlap.
fn overlap(a: [i32; 4], b: [i32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// The area from a line `frames: area <x> <y> <width> <height>`, as
/// (left, top, right, bottom).
fn area_of(line: &str) -> Option<[i32; 4]> {
    let rest = line.trim().strip_prefix("frames: area ")?;
    let v: Vec<i32> = rest
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    match v[..] {
        [x, y, w, h] if w > 0 && h > 0 => Some([x, y, x + w, y + h]),
        _ => None,
    }
}

/// What the frames of a span say.
#[derive(Debug, Clone, Default, PartialEq)]
struct Verdict {
    seconds: f64,
    refreshes: u64,
    frames: usize,
    /// Refreshes with no new frame, at the span's ends too.
    skipped: u64,
    /// The most refreshes from one frame to the next.
    longest: u64,
    dropped: u64,
    missed: u64,
    late: u64,
}

impl Verdict {
    fn smooth(&self) -> bool {
        self.frames >= 2 && self.skipped == 0 && self.dropped == 0 && self.missed == 0
    }
}

fn judge(frames: &[Frame]) -> Verdict {
    let (Some(first), Some(last)) = (frames.first(), frames.last()) else {
        return Verdict::default();
    };
    let mut skipped = 0;
    let mut longest = 0;
    for w in frames.windows(2) {
        let gap = w[1].refresh.saturating_sub(w[0].refresh);
        skipped += gap.saturating_sub(1);
        longest = longest.max(gap);
    }
    Verdict {
        seconds: last.at - first.at,
        refreshes: last.refresh.saturating_sub(first.refresh),
        frames: frames.len(),
        skipped,
        longest,
        dropped: last.dropped.saturating_sub(first.dropped),
        missed: last.missed.saturating_sub(first.missed),
        late: last.late.saturating_sub(first.late),
    }
}

/// The frames between `start` and `stop` (seconds; none: the ends).
fn span(frames: &[Frame], start: Option<f64>, stop: Option<f64>) -> Vec<Frame> {
    frames
        .iter()
        .filter(|f| start.is_none_or(|s| f.at >= s) && stop.is_none_or(|s| f.at <= s))
        .copied()
        .collect()
}

const CSV_HEADER: &str =
    "kind,at_s,refresh,dwm_dropped,dwm_missed,dwm_late,together,touches,in_span";

/// Whether the span was smooth: with an area, a change of it at every
/// refresh and nothing dropped or missed by the compositor; without, a
/// new frame at every refresh.
fn smooth(v: &Verdict, area: Option<&AreaVerdict>) -> bool {
    match area {
        Some(a) => a.smooth() && v.dropped == 0 && v.missed == 0,
        None => v.smooth(),
    }
}

fn summary(label: &str, hz: f64, v: &Verdict, area: Option<&AreaVerdict>) -> String {
    let mut s = String::from(
        "| run | refresh | span | refreshes | desktop frames | refreshes with no new frame | longest gap (refreshes) | DWM dropped | DWM missed | DWM late |\n\
         |---|---|---|---|---|---|---|---|---|---|\n",
    );
    s.push_str(&format!(
        "| {label} | {hz:.2} Hz | {:.1} s | {} | {} | {} | {} | {} | {} | {} |\n\n",
        v.seconds, v.refreshes, v.frames, v.skipped, v.longest, v.dropped, v.missed, v.late
    ));
    if let Some(a) = area {
        s.push_str(
            "| frames that changed the area | refreshes that left it as it was | longest gap (refreshes) | seen together |\n\
             |---|---|---|---|\n",
        );
        s.push_str(&format!(
            "| {} | {} | {} | {} |\n\n",
            a.changes, a.skipped, a.longest, a.together
        ));
    }
    let moved = area.map_or(v.frames >= 2, |a| a.changes >= 2);
    s.push_str(if smooth(v, area) {
        if area.is_some() {
            "No dropped frames: the area changed at every refresh of the span.\n"
        } else {
            "No dropped frames: a new frame at every refresh of the span.\n"
        }
    } else if !moved {
        "Nothing moved in the span.\n"
    } else if area.is_some_and(|a| a.together > 0) {
        "The counter saw frames together: measure again.\n"
    } else {
        "Frames were dropped.\n"
    });
    s
}

pub fn task_frames(args: &[String]) -> Result<(), String> {
    if let Some(i) = args.iter().position(|a| a == "--judge") {
        let csv = args
            .get(i + 1)
            .ok_or_else(|| format!("--judge needs a CSV\n{USAGE}"))?;
        return judge_csv(std::path::Path::new(csv));
    }
    let o = Options::parse(args)?;
    #[cfg(not(windows))]
    {
        let _ = o;
        Err("measure --frames reads the desktop compositor: Windows only".to_owned())
    }
    #[cfg(windows)]
    run(&o)
}

/// A run's rows that say one thing of all of it, their value in the second
/// field: the marks, the main display's rate, and whether the area that was
/// named was followed (1) or could not be (0).
const START: &str = "start";
const STOP: &str = "stop";
const DISPLAY_HZ: &str = "display_hz";
const AREA: &str = "area";

/// What is inside the span a run's CSV marks. An error: a row that is none,
/// or a run whose area could not be followed.
fn read_csv(text: &str) -> Result<Run, String> {
    let mut run = Run::default();
    for (n, line) in text.lines().enumerate().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        let bad = || format!("line {}: {line}", n + 1);
        if f.len() != 9 {
            return Err(bad());
        }
        if f[8] != "1" {
            continue;
        }
        let at: f64 = f[1].parse().map_err(|_| bad())?;
        let int = |s: &str| s.parse::<u64>().map_err(|_| bad());
        match f[0] {
            START => run.start = Some(at),
            STOP => run.stop = Some(at),
            DISPLAY_HZ => run.display_hz = Some(at),
            AREA if at > 0.0 => {
                run.changes.get_or_insert_default();
            }
            AREA => return Err("the area could not be followed: nothing to judge".to_owned()),
            "dwm" => run.frames.push(Frame {
                at,
                refresh: int(f[2])?,
                dropped: int(f[3])?,
                missed: int(f[4])?,
                late: int(f[5])?,
            }),
            "display" => run.changes.get_or_insert_default().push(Change {
                at,
                together: int(f[6])? as u32,
                touches: f[7] == "1",
            }),
            _ => return Err(bad()),
        }
    }
    Ok(run)
}

/// The compositor's rate over `frames`: refreshes over seconds.
fn rate(frames: &[Frame]) -> f64 {
    match (frames.first(), frames.last()) {
        (Some(a), Some(b)) if b.at > a.at => (b.refresh - a.refresh) as f64 / (b.at - a.at),
        _ => 0.0,
    }
}

/// `--judge`: a run's CSV judged again, its summary written again beside
/// it.
fn judge_csv(path: &std::path::Path) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let run = read_csv(&text)?;
    let hz = rate(&run.frames);
    let (verdict, area) = run.judged(hz);
    let label = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let mut note = format!(
        "judged again from {} (each change of the area placed in the refresh it came in)\n\n",
        path.display()
    );
    if run.display_hz.is_none() {
        note.push_str(
            "a run of an earlier version: its rows do not say when it was marked (the span's \
             ends are not judged), the main display's rate (the compositor's is taken) or \
             whether an area could not be followed (the whole desktop is judged then)\n\n",
        );
    }
    let table = summary(&label, hz, &verdict, area.as_ref());
    let md = path.with_extension("md");
    std::fs::write(&md, format!("{note}{table}")).map_err(|e| format!("{}: {e}", md.display()))?;
    println!("{note}{table}");
    if smooth(&verdict, area.as_ref()) {
        Ok(())
    } else {
        Err("frames were dropped, or nothing moved".to_owned())
    }
}

/// What the program printed, in seconds from the start.
#[derive(Debug, Default)]
struct Marks {
    start: Option<f64>,
    stop: Option<f64>,
    area: Option<[i32; 4]>,
}

#[cfg(windows)]
fn run(o: &Options) -> Result<(), String> {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use crate::measure as win;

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
    let started_input = win::last_input_tick();
    let t0 = Instant::now();
    let clock = display::Clock::now();
    // The main display's frames, followed until `done`.
    let done = Arc::new(AtomicBool::new(false));
    let watcher = {
        let done = Arc::clone(&done);
        std::thread::spawn(move || display::follow(&clock, &done))
    };
    let marks: Arc<Mutex<Marks>> = Arc::default();
    let mut child = match o.run.split_first() {
        Some((program, rest)) => {
            println!(
                "measuring the frames while {program} runs -> {}",
                out.display()
            );
            let mut child = Command::new(program)
                .args(rest)
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| format!("{program}: {e}"))?;
            let stdout = child.stdout.take().expect("piped");
            let marks = Arc::clone(&marks);
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    let at = t0.elapsed().as_secs_f64();
                    // A test harness may have begun the line ("test … ").
                    if let Some(i) = line.find("frames: ") {
                        let mut m = marks.lock().expect("marks");
                        match line[i..].trim() {
                            "frames: start" => m.start = Some(at),
                            "frames: stop" => m.stop = Some(at),
                            other => {
                                if let Some(a) = area_of(other) {
                                    m.area = Some(a);
                                }
                            }
                        }
                    }
                    println!("{line}");
                }
            });
            Some(child)
        }
        None => {
            println!(
                "measuring the frames for {:.0} s -> {}",
                o.seconds,
                out.display()
            );
            None
        }
    };
    let hz = dwm::timing().map_or(0.0, |t| t.hz);
    let mut frames: Vec<Frame> = Vec::new();
    let mut last = None;
    let mut touched = false;
    let mut status = None;
    loop {
        if let Some(c) = child.as_mut() {
            if let Some(s) = c.try_wait().map_err(|e| e.to_string())? {
                status = Some(s);
                break;
            }
        } else if t0.elapsed().as_secs_f64() >= o.seconds {
            break;
        }
        if o.guard && win::last_input_tick() != started_input {
            touched = true;
            if let Some(c) = child.as_mut() {
                // Ours: started above.
                let _ = c.kill();
                let _ = c.wait();
            }
            break;
        }
        dwm::flush();
        let Some(t) = dwm::timing() else {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        };
        if last == Some(t.frame) {
            // Nothing new was composed: the compositor is idle.
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        last = Some(t.frame);
        frames.push(Frame {
            at: t0.elapsed().as_secs_f64(),
            refresh: t.refresh,
            dropped: t.dropped,
            missed: t.missed,
            late: t.late,
        });
    }
    done.store(true, Ordering::Relaxed);
    let followed = watcher
        .join()
        .unwrap_or_else(|_| Err("the display's follower stopped".to_owned()));
    let mut m = std::mem::take(&mut *marks.lock().map_err(|e| e.to_string())?);
    if m.area.is_none() {
        m.area = o.area;
    }
    let inside = |at: f64| m.start.is_none_or(|s| at >= s) && m.stop.is_none_or(|s| at <= s);
    // The area's part of each frame of the main display.
    let mut note = String::new();
    let changes: Option<Vec<Change>> = match (m.area, &followed) {
        (Some(area), Ok(f)) => {
            let [l, t, r, b] = area;
            let (x, y) = f.origin;
            let area = [l - x, t - y, r - x, b - y];
            Some(
                f.frames
                    .iter()
                    .map(|s| Change {
                        at: s.at,
                        together: s.together,
                        touches: s.rects.iter().any(|r| overlap(*r, area)),
                    })
                    .collect(),
            )
        }
        (Some(_), Err(e)) => {
            note.push_str(&format!("the area could not be followed: {e}\n\n"));
            None
        }
        (None, _) => None,
    };
    // The main display's own rate (the compositor's may be another
    // display's), unless it says less than any display refreshes at (a
    // virtual machine's says 1 Hz).
    let display_hz = followed
        .as_ref()
        .map_or(hz, |f| if f.hz >= 24.0 { f.hz } else { hz });
    let mut csv = String::from(CSV_HEADER);
    csv.push('\n');
    let area = m.area.map(|_| if changes.is_some() { 1.0 } else { 0.0 });
    for (what, value) in [
        (START, m.start),
        (STOP, m.stop),
        (DISPLAY_HZ, Some(display_hz)),
        (AREA, area),
    ] {
        if let Some(value) = value {
            csv.push_str(&format!("{what},{value:.4},,,,,,,1\n"));
        }
    }
    for f in &frames {
        csv.push_str(&format!(
            "dwm,{:.4},{},{},{},{},,,{}\n",
            f.at,
            f.refresh,
            f.dropped,
            f.missed,
            f.late,
            inside(f.at) as u8
        ));
    }
    for c in changes.iter().flatten() {
        csv.push_str(&format!(
            "display,{:.4},,,,,{},{},{}\n",
            c.at,
            c.together,
            c.touches as u8,
            inside(c.at) as u8
        ));
    }
    std::fs::write(&out, csv).map_err(|e| format!("{}: {e}", out.display()))?;
    let inside = Run {
        frames: span(&frames, m.start, m.stop),
        changes: changes.as_ref().map(|c| span_changes(c, m.start, m.stop)),
        start: m.start,
        stop: m.stop,
        display_hz: Some(display_hz),
    };
    let (verdict, area) = inside.judged(hz);
    if let Some(s) = status {
        note.push_str(&format!("the program exited: {s}\n\n"));
    }
    if touched {
        note.push_str("stopped at user input\n\n");
    }
    if area.is_some() && (display_hz - hz).abs() > 0.5 {
        note.push_str(&format!(
            "the main display refreshes at {display_hz:.2} Hz, the compositor's clock at {hz:.2} Hz\n\n"
        ));
    }
    let table = summary(&o.label, hz, &verdict, area.as_ref());
    let md = out.with_extension("md");
    std::fs::write(&md, format!("{note}{table}")).map_err(|e| format!("{}: {e}", md.display()))?;
    println!("\n{note}{table}");
    println!("CSV: {}\nsummary: {}", out.display(), md.display());
    if touched {
        return Err("stopped: someone used the PC".to_owned());
    }
    if status.is_some_and(|s| !s.success()) {
        return Err("the program failed".to_owned());
    }
    if m.area.is_some() && area.is_none() {
        return Err("the area could not be followed".to_owned());
    }
    if smooth(&verdict, area.as_ref()) {
        Ok(())
    } else {
        Err("frames were dropped, or nothing moved".to_owned())
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod dwm {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmFlush, DwmGetCompositionTimingInfo, DWM_TIMING_INFO};

    /// The compositor's counts after a frame.
    pub struct Timing {
        pub hz: f64,
        pub frame: u64,
        pub refresh: u64,
        pub dropped: u64,
        pub missed: u64,
        pub late: u64,
    }

    /// Waits for the compositor's next frame.
    pub fn flush() {
        // SAFETY: no arguments.
        let _ = unsafe { DwmFlush() };
    }

    pub fn timing() -> Option<Timing> {
        let mut info = DWM_TIMING_INFO {
            cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` is sized as asked; the null window means the
        // whole desktop's compositor.
        unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut info) }.ok()?;
        let rate = info.rateRefresh;
        let hz = if rate.uiDenominator == 0 {
            0.0
        } else {
            f64::from(rate.uiNumerator) / f64::from(rate.uiDenominator)
        };
        // The refresh the frame was made for, where the compositor says.
        let refresh = if info.cRefreshFrame != 0 {
            info.cRefreshFrame
        } else {
            info.cRefresh
        };
        Some(Timing {
            hz,
            frame: info.cFrame,
            refresh,
            dropped: info.cFramesDropped,
            missed: info.cFramesMissed,
            late: info.cFramesLate,
        })
    }
}

/// The main display's frames through Desktop Duplication: when each was
/// shown and where it changed (never its pixels).
#[cfg(windows)]
#[allow(unsafe_code)]
mod display {
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows::core::Interface;
    use windows::Win32::Foundation::{HMODULE, RECT};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
        DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_MOVE_RECT,
    };
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
    };

    /// Seconds from the start, from the performance counter.
    #[derive(Clone, Copy)]
    pub struct Clock {
        start: i64,
        per_second: f64,
    }

    impl Clock {
        pub fn now() -> Self {
            let (mut start, mut per_second) = (0, 1);
            // SAFETY: each writes the one value it is given.
            unsafe {
                let _ = QueryPerformanceFrequency(&mut per_second);
                let _ = QueryPerformanceCounter(&mut start);
            }
            Self {
                start,
                per_second: per_second.max(1) as f64,
            }
        }

        fn seconds(&self, counter: i64) -> f64 {
            (counter - self.start) as f64 / self.per_second
        }
    }

    /// A frame of the display.
    pub struct Shown {
        pub at: f64,
        pub together: u32,
        /// Where it changed (left, top, right, bottom), from the display's
        /// top-left corner.
        pub rects: Vec<[i32; 4]>,
    }

    pub struct Followed {
        /// The display's top-left corner on the desktop.
        pub origin: (i32, i32),
        /// Its refresh rate.
        pub hz: f64,
        pub frames: Vec<Shown>,
    }

    /// Follows the display holding the desktop's origin until `done`.
    pub fn follow(clock: &Clock, done: &AtomicBool) -> Result<Followed, String> {
        // It mostly waits; woken first, it sees each frame on its own.
        // SAFETY: this thread's own priority.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
        let (dup, origin, _device) = open().map_err(|e| e.to_string())?;
        // SAFETY: reads the duplication's description.
        let rate = unsafe { dup.GetDesc() }.ModeDesc.RefreshRate;
        let hz = if rate.Denominator == 0 {
            0.0
        } else {
            f64::from(rate.Numerator) / f64::from(rate.Denominator)
        };
        let mut frames = Vec::new();
        while !done.load(Ordering::Relaxed) {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource = None;
            // SAFETY: `info` and `resource` take what the call gives.
            match unsafe { dup.AcquireNextFrame(50, &mut info, &mut resource) } {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
                Err(e) => return Err(e.to_string()),
            }
            drop(resource);
            // A frame where only the pointer changed has no present time.
            let shown = if info.LastPresentTime != 0 {
                Some(Shown {
                    at: clock.seconds(info.LastPresentTime),
                    together: info.AccumulatedFrames,
                    rects: rects(&dup, &info),
                })
            } else {
                None
            };
            // SAFETY: the frame acquired above.
            unsafe { dup.ReleaseFrame() }.map_err(|e| e.to_string())?;
            frames.extend(shown);
        }
        Ok(Followed { origin, hz, frames })
    }

    /// Where the frame `info` changed: its dirty rectangles and where its
    /// moved ones went.
    fn rects(dup: &IDXGIOutputDuplication, info: &DXGI_OUTDUPL_FRAME_INFO) -> Vec<[i32; 4]> {
        let room = info.TotalMetadataBufferSize as usize;
        if room == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut moved = vec![
            DXGI_OUTDUPL_MOVE_RECT::default();
            room / std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>() + 1
        ];
        let mut used = 0u32;
        // SAFETY: the buffer holds `room` bytes at least.
        if unsafe { dup.GetFrameMoveRects(room as u32, moved.as_mut_ptr(), &mut used) }.is_ok() {
            let n = used as usize / std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>();
            out.extend(moved[..n].iter().map(|m| side(m.DestinationRect)));
        }
        let mut dirty = vec![RECT::default(); room / std::mem::size_of::<RECT>() + 1];
        // SAFETY: as above.
        if unsafe { dup.GetFrameDirtyRects(room as u32, dirty.as_mut_ptr(), &mut used) }.is_ok() {
            let n = used as usize / std::mem::size_of::<RECT>();
            out.extend(dirty[..n].iter().map(|r| side(*r)));
        }
        out
    }

    fn side(r: RECT) -> [i32; 4] {
        [r.left, r.top, r.right, r.bottom]
    }

    /// The duplication of the display holding (0, 0), its corner, and the
    /// device it needs.
    fn open() -> windows::core::Result<(IDXGIOutputDuplication, (i32, i32), ID3D11Device)> {
        // SAFETY: DXGI and Direct3D calls with valid arguments; what they
        // give is kept for as long as it is used.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut a = 0;
            while let Ok(adapter) = factory.EnumAdapters1(a) {
                let mut o = 0;
                while let Ok(output) = adapter.EnumOutputs(o) {
                    let desc = output.GetDesc()?;
                    let r = desc.DesktopCoordinates;
                    if desc.AttachedToDesktop.as_bool()
                        && r.left <= 0
                        && 0 < r.right
                        && r.top <= 0
                        && 0 < r.bottom
                    {
                        let mut device = None;
                        D3D11CreateDevice(
                            &adapter,
                            D3D_DRIVER_TYPE_UNKNOWN,
                            HMODULE::default(),
                            D3D11_CREATE_DEVICE_FLAG(0),
                            None,
                            D3D11_SDK_VERSION,
                            Some(&mut device),
                            None,
                            None,
                        )?;
                        let device = device.ok_or_else(windows::core::Error::empty)?;
                        let dup = output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?;
                        return Ok((dup, (r.left, r.top), device));
                    }
                    o += 1;
                }
                a += 1;
            }
            Err(windows::core::Error::new(
                windows::Win32::Foundation::E_FAIL,
                "no display holds the desktop's origin",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    fn frame(at: f64, refresh: u64) -> Frame {
        Frame {
            at,
            refresh,
            dropped: 0,
            missed: 0,
            late: 0,
        }
    }

    #[test]
    fn arguments_are_read_and_the_program_takes_the_rest() {
        let o = Options::parse(&s(&[
            "--frames",
            "--label",
            "long",
            "--no-guard",
            "--run",
            "a.exe",
            "--exact",
            "x",
        ]))
        .unwrap();
        assert_eq!(o.label, "long");
        assert!(!o.guard);
        assert_eq!(o.run, s(&["a.exe", "--exact", "x"]));
        assert_eq!(Options::parse(&s(&["--frames"])).unwrap().seconds, 10.0);
        assert!(Options::parse(&s(&["--frames", "--run"])).is_err());
        assert!(Options::parse(&s(&["--frames", "--seconds", "0"])).is_err());
        assert!(Options::parse(&s(&["--frames", "--label", "a b"])).is_err());
        let o = Options::parse(&s(&["--frames", "--area", "1", "2", "30", "40"])).unwrap();
        assert_eq!(o.area, Some([1, 2, 31, 42]));
        assert!(Options::parse(&s(&["--frames", "--area", "1", "2", "30"])).is_err());
    }

    #[test]
    fn a_frame_every_refresh_is_smooth() {
        let frames: Vec<Frame> = (0..60).map(|i| frame(i as f64 / 60.0, 100 + i)).collect();
        let v = judge(&frames);
        assert_eq!(
            (v.refreshes, v.frames, v.skipped, v.longest),
            (59, 60, 0, 1)
        );
        assert!(v.smooth());
    }

    #[test]
    fn a_refresh_without_a_frame_is_a_drop() {
        let frames = [
            frame(0.0, 10),
            frame(0.1, 11),
            frame(0.2, 14),
            frame(0.3, 15),
        ];
        let v = judge(&frames);
        assert_eq!((v.skipped, v.longest), (2, 3));
        assert!(!v.smooth());
    }

    #[test]
    fn the_compositors_own_counts_are_differences() {
        let mut a = frame(0.0, 1);
        a.dropped = 5;
        let mut b = frame(0.1, 2);
        b.dropped = 6;
        let v = judge(&[a, b]);
        assert_eq!(v.dropped, 1);
        assert!(!v.smooth());
    }

    #[test]
    fn only_the_marked_span_is_judged() {
        let frames = [frame(0.0, 1), frame(1.0, 5), frame(2.0, 6), frame(3.0, 9)];
        let inside = span(&frames, Some(0.5), Some(2.5));
        assert_eq!(inside.len(), 2);
        assert!(judge(&inside).smooth());
        assert_eq!(span(&frames, None, None).len(), 4);
    }

    fn change(at: f64, touches: bool) -> Change {
        Change {
            at,
            together: 1,
            touches,
        }
    }

    /// `n` refreshes at `hz`.
    fn grid(hz: f64, n: usize) -> Vec<f64> {
        (0..n).map(|i| i as f64 / hz).collect()
    }

    #[test]
    fn the_area_changing_every_refresh_is_smooth() {
        let hz = 144.0;
        let changes: Vec<Change> = (0..144)
            .map(|i| change((i as f64 + 0.3) / hz, true))
            .collect();
        let a = judge_area(&changes, &grid(hz, 145));
        assert_eq!(
            (a.changes, a.skipped, a.longest, a.together),
            (144, 0, 1, 0)
        );
        assert!(a.smooth());
        // Frames elsewhere on the display between them change nothing.
        let mut more = changes.clone();
        more.push(change(0.5 / hz, false));
        assert!(judge_area(&more, &grid(hz, 145)).smooth());
    }

    #[test]
    fn a_frame_read_late_then_one_read_early_is_no_drop() {
        // 1.9 refreshes apart, then 0.1: each in its own refresh.
        let hz = 240.0;
        let at = [0.05, 1.05, 2.95, 3.05, 4.05].map(|r| change(r / hz, true));
        let a = judge_area(&at, &grid(hz, 6));
        assert_eq!((a.skipped, a.longest), (0, 1));
        assert!(a.smooth());
    }

    #[test]
    fn a_refresh_that_leaves_the_area_is_a_drop() {
        let hz = 60.0;
        let changes = [
            change(0.2 / hz, true),
            change(1.2 / hz, true),
            change(4.2 / hz, true),
        ];
        let a = judge_area(&changes, &grid(hz, 6));
        assert_eq!((a.skipped, a.longest), (2, 3));
        assert!(!a.smooth());
    }

    #[test]
    fn only_the_refreshes_between_the_first_change_and_the_last_count() {
        let hz = 60.0;
        let changes = [change(3.2 / hz, true), change(4.2 / hz, true)];
        let a = judge_area(&changes, &grid(hz, 10));
        assert_eq!((a.skipped, a.longest), (0, 1));
        // Without the compositor's frames, a grid at the display's rate.
        let g = refreshes(&[], &changes, false, hz);
        assert_eq!(judge_area(&changes, &g).skipped, 0);
    }

    #[test]
    fn a_runs_rows_are_read_back_inside_its_span() {
        let csv = "kind,at_s,refresh,dwm_dropped,dwm_missed,dwm_late,together,touches,in_span\n\
                   dwm,0.1000,7,0,0,0,,,0\n\
                   dwm,0.2000,8,1,0,0,,,1\n\
                   dwm,0.3000,9,1,0,0,,,1\n\
                   display,0.2500,,,,,1,1,1\n\
                   display,0.2600,,,,,2,0,0\n";
        let run = read_csv(csv).unwrap();
        let read: Vec<u64> = run.frames.iter().map(|f| f.refresh).collect();
        assert_eq!(read, [8, 9]);
        let changes = run.changes.unwrap();
        assert_eq!(changes.len(), 1);
        assert!(changes[0].touches);
        assert!((rate(&run.frames) - 10.0).abs() < 1e-9);
        assert!(run.display_hz.is_none(), "an earlier version's");
        assert!(read_csv("head\ndwm,1\n").is_err());
        // What a run says of all of it.
        let all = "kind\nstart,0.1500,,,,,,,1\nstop,0.9000,,,,,,,1\n\
                   display_hz,144.0000,,,,,,,1\narea,1.0000,,,,,,,1\n";
        let run = read_csv(all).unwrap();
        assert_eq!((run.start, run.stop), (Some(0.15), Some(0.9)));
        assert_eq!(run.display_hz, Some(144.0));
        assert!(run.changes.is_some_and(|c| c.is_empty()), "none came");
        // An area that could not be followed is not the whole desktop's.
        assert!(read_csv("kind\narea,0.0000,,,,,,,1\n").is_err());
    }

    /// What moves stops, or starts, long before the program says so: those
    /// refreshes were dropped too.
    #[test]
    fn what_stops_before_the_stop_mark_was_dropped() {
        let hz = 60.0;
        let run = |from: u64, to: u64| Run {
            frames: (0..600).map(|i| frame(i as f64 / hz, i)).collect(),
            changes: Some(
                (from..to)
                    .map(|i| change((i as f64 + 0.3) / hz, true))
                    .collect(),
            ),
            start: Some(0.0),
            stop: Some(599.5 / hz),
            display_hz: Some(hz),
        };
        // From the first frame or two to the last.
        for (from, to) in [(0, 600), (2, 599)] {
            let (v, a) = run(from, to).judged(hz);
            assert!(smooth(&v, a.as_ref()), "{from} to {to}: {a:?}");
        }
        // Frozen after a second of ten; begun a second late.
        for (from, to) in [(0, 60), (60, 600)] {
            let (v, a) = run(from, to).judged(hz);
            assert!(!smooth(&v, a.as_ref()), "{from} to {to}: {a:?}");
            assert!(a.unwrap().skipped > 50);
        }
        // Without marks the ends are not known.
        let mut free = run(0, 60);
        (free.start, free.stop) = (None, None);
        let (v, a) = free.judged(hz);
        assert!(smooth(&v, a.as_ref()));
        // The whole desktop judged: its frames stop.
        let mut still = run(0, 0);
        still.changes = None;
        still.frames.truncate(60);
        assert!(!still.judged(hz).0.smooth());
    }

    #[test]
    fn frames_seen_together_say_nothing() {
        let mut c = change(1.2 / 60.0, true);
        c.together = 2;
        let a = judge_area(&[change(0.2 / 60.0, true), c], &grid(60.0, 3));
        assert_eq!(a.together, 1);
        assert!(!a.smooth());
    }

    #[test]
    fn the_area_is_read_from_its_line() {
        assert_eq!(
            area_of("frames: area 64 80 400 300"),
            Some([64, 80, 464, 380])
        );
        assert_eq!(area_of("  frames: area -10 0 5 5 "), Some([-10, 0, -5, 5]));
        assert_eq!(area_of("frames: area 1 2 3"), None);
        assert_eq!(area_of("frames: area 1 2 0 4"), None);
        assert_eq!(area_of("frames: start"), None);
    }

    #[test]
    fn rectangles_overlap_only_when_they_share_pixels() {
        let a = [0, 0, 10, 10];
        assert!(overlap(a, [5, 5, 20, 20]));
        assert!(!overlap(a, [10, 0, 20, 10]));
        assert!(!overlap(a, [0, 10, 10, 20]));
        let inside = span_changes(&[change(0.0, true), change(2.0, true)], Some(1.0), None);
        assert_eq!(inside.len(), 1);
    }

    #[test]
    fn with_an_area_the_area_decides() {
        let v = Verdict {
            frames: 100,
            ..Verdict::default()
        };
        let a = AreaVerdict {
            changes: 100,
            ..AreaVerdict::default()
        };
        assert!(smooth(&v, Some(&a)));
        let late = AreaVerdict {
            skipped: 1,
            ..a.clone()
        };
        assert!(!smooth(&v, Some(&late)));
        let dropped = Verdict {
            dropped: 1,
            ..v.clone()
        };
        assert!(!smooth(&dropped, Some(&a)));
        assert!(summary("x", 60.0, &v, Some(&a)).contains("the area changed at every refresh"));
    }

    #[test]
    fn nothing_moving_is_not_smooth() {
        assert!(!judge(&[]).smooth());
        assert!(!judge(&[frame(0.0, 1)]).smooth());
    }
}
