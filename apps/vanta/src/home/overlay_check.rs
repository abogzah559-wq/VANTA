//! The smoothness checks (`08` §4 batch A): the overlay's (T1; `04` S5)
//! and the bar's (T3; `04` S1.9), which is the same with the VANTA bar
//! turned on in place of the overlay, and without the last two minutes.
//!
//! The overlay's: with a game in front, half a minute while it settles (not counted), then a
//! minute with the overlay off, a minute with it on, twice, and a minute
//! off and one with the overlay under the Low-impact rule (`04` S5's last
//! way to keep the game in independent flip: hidden while the game holds
//! the pointer); every second the frame-rate service's reading of
//! that game (its rate, its 1 % low, the spread of its frame times, how
//! its frames reach the screen) and whether the plate showed. Then the
//! player's own answer to «هل تحس بفرق في النعومة؟», of the way the game
//! will be played, and a report in the folder given: `report.json`,
//! and `report.html` in Arabic.
//!
//! Passed when the game's present mode is the same with the plate, and
//! its average rate is within 0.5 %, its 1 % low within 1 % and the
//! spread of its frame times within 3 % (`04` S5); the Low-impact minute
//! is judged the same way, apart. What the check learns from the plate's
//! present modes is kept as the game's rule (S5.6,
//! [`super::overlay::learned`]), unless the user chose one; while it
//! runs, the rule of each phase stands over the game's own
//! ([`super::overlay::try_rule`]).
//!
//! `vanta.exe --self-test <overlay or bar> <folder>` (development builds;
//! [`super::self_test`] starts it, with [`BACK`]: VANTA starts again when
//! it ends). The settings it turned are put back. With
//! `VANTA_FPS_INSTANCE` set and `vanta-fps.exe` beside it, it starts the
//! frame service's console run under that name, which ends with it (the
//! installed service is left alone).
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use vanta_core::overlay::Compat;
use vanta_fps::PresentMode;
use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDCANCEL, IDYES, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK,
    MB_OKCANCEL, MB_RIGHT, MB_RTLREADING, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MESSAGEBOX_STYLE,
};

use crate::sensors::{self, Game, Needs};

/// The argument that runs one.
pub const ARG: &str = "--self-test";
/// The argument, last, that starts VANTA again after it.
pub const BACK: &str = "--back";
/// Given after them by a program that tells the player what to do and asks
/// how the game felt itself: the check begins at once, and ends without a
/// word.
const TOLD: &str = "--told";

pub(super) fn is_told() -> bool {
    std::env::args().any(|a| a == TOLD)
}

/// What a check turns on and off over the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Subject {
    Overlay,
    Bar,
    /// What a recording costs a game ([`super::capture_check`]).
    Capture,
}

impl Subject {
    pub const ALL: [Subject; 3] = [Subject::Overlay, Subject::Bar, Subject::Capture];

    /// Its name as an argument, and its reports' folder.
    pub fn id(self) -> &'static str {
        match self {
            Subject::Overlay => "overlay",
            Subject::Bar => "bar",
            Subject::Capture => "capture",
        }
    }

    /// The phases, in order, from when the game is there.
    pub fn order(self) -> &'static [Way] {
        match self {
            Subject::Overlay => &ORDER,
            Subject::Bar => &BAR_ORDER,
            Subject::Capture => &super::capture_check::ORDER,
        }
    }

    /// The way that is judged against [`Way::Off`].
    fn way(self) -> Way {
        match self {
            Subject::Overlay => Way::Plate,
            Subject::Bar => Way::Bar,
            Subject::Capture => Way::Replay,
        }
    }

    /// What it is, in the report.
    fn check(self) -> &'static str {
        match self {
            Subject::Overlay => "T1 overlay smoothness",
            Subject::Bar => "T3 bar in a game",
            Subject::Capture => "T2 capture cost",
        }
    }

    /// Its report's title, and what it calls the ways.
    fn words(self) -> [&'static str; 4] {
        match self {
            Subject::Overlay => [
                "فحص نعومة طبقة الأداء",
                "بدون الطبقة",
                "مع الطبقة",
                "الثواني والطبقة ظاهرة",
            ],
            Subject::Bar => [
                "فحص شريط VANTA داخل اللعبة",
                "بدون الشريط",
                "مع الشريط",
                "الثواني والشريط يعمل",
            ],
            // Its report has words of its own.
            Subject::Capture => ["فحص تكلفة التسجيل", "", "", ""],
        }
    }
}

/// The check the arguments after [`ARG`] ask for: what, the report's
/// folder, and whether VANTA starts again after it.
pub fn asked(args: &[String]) -> Option<(Subject, PathBuf, bool)> {
    let id = args.first()?;
    let subject = Subject::ALL.into_iter().find(|s| s.id() == id)?;
    let dir = args.get(1).filter(|a| *a != BACK);
    Some((
        subject,
        dir.map_or_else(|| PathBuf::from("."), PathBuf::from),
        args.last().is_some_and(|a| a == BACK),
    ))
}
/// Each phase lasts this long (but the first).
pub const PHASE: Duration = Duration::from_secs(60);
/// The first phase, while the game settles, lasts this long.
pub const SETTLING: Duration = Duration::from_secs(30);

/// What is over the game in a phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Way {
    /// The game settles; not counted.
    Settling,
    /// Nothing of VANTA's.
    Off,
    /// The overlay's plate, shown all the while.
    Plate,
    /// The overlay under the Low-impact rule.
    LowImpact,
    /// The VANTA bar in place of Windows' taskbar.
    Bar,
    /// The instant replay is kept.
    Replay,
    /// A recording runs.
    Record,
    /// Another program's instant replay, which the user turned on.
    Other,
}

impl Way {
    /// The rule the overlay follows in it.
    fn rule(self) -> Compat {
        match self {
            Way::LowImpact => Compat::LowImpact,
            _ => Compat::Topmost,
        }
    }

    /// Whether the overlay is on in it.
    fn overlay(self) -> bool {
        matches!(self, Way::Plate | Way::LowImpact)
    }
}

/// The phases, in order, from when the game is there.
pub const ORDER: [Way; 7] = [
    Way::Settling,
    Way::Off,
    Way::Plate,
    Way::Off,
    Way::Plate,
    Way::Off,
    Way::LowImpact,
];
/// The bar's, in order.
pub const BAR_ORDER: [Way; 5] = [Way::Settling, Way::Off, Way::Bar, Way::Off, Way::Bar];
/// The seconds left out at each phase's start, while the plate comes or
/// goes.
pub const SETTLE: usize = 5;
/// A second's 1 % low is over the ten before it: the first ten of a
/// phase reach into the one before.
const LOW_SPAN: usize = 10;
/// How long it waits for a game.
const WAIT_FOR_GAME: Duration = Duration::from_secs(15 * 60);

/// One second of the game's frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Second {
    pub fps: f64,
    pub frame_ms: f64,
    pub frame_sd: f64,
    pub low: f64,
    /// [`PresentMode`] as a number.
    pub mode: u32,
    /// The overlay's plate was over the game (the bar's check: the bar
    /// was on, hidden or not; the recording's: it ran).
    pub plate: bool,
    /// The recorder's share of one processor in it, percent.
    pub recorder: f64,
}

/// A phase's seconds.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Phase {
    pub way: Way,
    pub seconds: Vec<Second>,
}

/// Phases taken together.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Summary {
    pub fps: f64,
    pub low: f64,
    /// The spread of all their frame times, ms.
    pub frame_sd: f64,
    pub mode: String,
    #[serde(skip)]
    pub present: PresentMode,
    pub seconds: usize,
    /// How many of those seconds the plate showed.
    pub plate_shown: usize,
    /// How many of those seconds read each mode (Unknown too), most first.
    pub modes: Vec<(String, usize)>,
}

/// The phases of `way`, each without its first seconds; none without a
/// second of frames.
pub fn summary(phases: &[Phase], way: Way) -> Option<Summary> {
    let mut kept: Vec<Second> = Vec::new();
    let mut lows: Vec<f64> = Vec::new();
    for p in phases.iter().filter(|p| p.way == way) {
        for (i, s) in p.seconds.iter().enumerate() {
            if s.fps <= 0.0 {
                continue;
            }
            if i >= SETTLE {
                kept.push(*s);
            }
            if i >= LOW_SPAN && s.low > 0.0 {
                lows.push(s.low);
            }
        }
    }
    if kept.is_empty() {
        return None;
    }
    let n = kept.len() as f64;
    let fps = kept.iter().map(|s| s.fps).sum::<f64>() / n;
    let low = if lows.is_empty() {
        0.0
    } else {
        lows.iter().sum::<f64>() / lows.len() as f64
    };
    // Every frame time of every second, from each second's count, mean and
    // spread.
    let frames: f64 = kept.iter().map(|s| s.fps).sum();
    let mean = kept.iter().map(|s| s.fps * s.frame_ms).sum::<f64>() / frames;
    let squares = kept
        .iter()
        .map(|s| s.fps * (s.frame_sd.powi(2) + s.frame_ms.powi(2)))
        .sum::<f64>()
        / frames;
    let frame_sd = (squares - mean * mean).max(0.0).sqrt();
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for s in &kept {
        *counts.entry(s.mode).or_default() += 1;
    }
    let mut modes: Vec<(u32, usize)> = counts.into_iter().collect();
    modes.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.cmp(&a.0)));
    let present = modes
        .iter()
        .find(|(m, _)| *m != 0)
        .map_or(PresentMode::Unknown, |(m, _)| PresentMode::from_u32(*m));
    Some(Summary {
        fps,
        low,
        frame_sd,
        mode: present.name().to_string(),
        present,
        seconds: kept.len(),
        plate_shown: kept.iter().filter(|s| s.plate).count(),
        modes: modes
            .into_iter()
            .map(|(m, n)| (PresentMode::from_u32(m).name().to_string(), n))
            .collect(),
    })
}

/// The overlay against no overlay.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Verdict {
    pub same_mode: bool,
    /// Changes with the overlay, %.
    pub fps: f64,
    pub low: f64,
    pub frame_sd: f64,
    pub passed: bool,
}

/// `04` S5's bounds.
pub const FPS_WITHIN: f64 = 0.5;
pub const LOW_WITHIN: f64 = 1.0;
pub const SD_WITHIN: f64 = 3.0;

pub fn verdict(off: &Summary, on: &Summary) -> Verdict {
    let change = |a: f64, b: f64| if a > 0.0 { (b - a) / a * 100.0 } else { 0.0 };
    let fps = change(off.fps, on.fps);
    let low = change(off.low, on.low);
    let frame_sd = change(off.frame_sd, on.frame_sd);
    let same_mode = off.present == on.present;
    Verdict {
        same_mode,
        fps,
        low,
        frame_sd,
        passed: same_mode
            && fps.abs() <= FPS_WITHIN
            && low.abs() <= LOW_WITHIN
            && frame_sd.abs() <= SD_WITHIN,
    }
}

/// The whole report.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub check: &'static str,
    #[serde(skip)]
    pub subject: Subject,
    pub version: &'static str,
    pub game: String,
    pub phases: Vec<Phase>,
    pub off: Option<Summary>,
    /// With the overlay's plate, or the bar.
    pub on: Option<Summary>,
    pub verdict: Option<Verdict>,
    /// With the overlay under the Low-impact rule.
    pub low_impact: Option<Summary>,
    pub low_impact_verdict: Option<Verdict>,
    /// The game's rule the check learned (from the plate).
    pub learned: Option<Compat>,
    /// «هل تحس بفرق في النعومة؟»: true for yes.
    pub feels_different: Option<bool>,
}

impl Report {
    pub fn new(
        subject: Subject,
        game: &str,
        phases: Vec<Phase>,
        feels_different: Option<bool>,
    ) -> Self {
        let off = summary(&phases, Way::Off);
        let on = summary(&phases, subject.way());
        let low_impact = summary(&phases, Way::LowImpact);
        let against = |with: &Option<Summary>| match (&off, with) {
            (Some(a), Some(b)) => Some(verdict(a, b)),
            _ => None,
        };
        let verdict = against(&on);
        let low_impact_verdict = against(&low_impact);
        let learned = match (&off, &on) {
            (Some(a), Some(b)) if subject == Subject::Overlay => {
                Some(super::overlay::learned(a.present, b.present))
            }
            _ => None,
        };
        Report {
            check: subject.check(),
            subject,
            version: env!("CARGO_PKG_VERSION"),
            game: game.to_string(),
            phases,
            off,
            on,
            verdict,
            low_impact,
            low_impact_verdict,
            learned,
            feels_different,
        }
    }

    /// The Arabic summary.
    pub fn html(&self) -> String {
        let overlay = self.subject == Subject::Overlay;
        let [title, without, with, shown] = self.subject.words();
        let row = |name: &str, f: &dyn Fn(&Summary) -> String| {
            let cell = |s: &Option<Summary>| s.as_ref().map_or_else(String::new, f);
            let low = if overlay {
                format!("<td>{}</td>", cell(&self.low_impact))
            } else {
                String::new()
            };
            format!(
                "<tr><th>{name}</th><td>{}</td><td>{}</td>{low}</tr>",
                cell(&self.off),
                cell(&self.on),
            )
        };
        let result = |verdict: &Option<Verdict>| match verdict {
            Some(v) if v.passed => "ناجح: لا تغيّر عرض اللعبة ولا سلاستها".to_string(),
            Some(v) => format!(
                "غير ناجح: {}",
                [
                    (!v.same_mode).then_some("تغيّرت طريقة عرض اللعبة"),
                    (v.fps.abs() > FPS_WITHIN).then_some("تغيّر متوسط الإطارات"),
                    (v.low.abs() > LOW_WITHIN).then_some("تغيّر أدنى 1%"),
                    (v.frame_sd.abs() > SD_WITHIN).then_some("تغيّر تذبذب زمن الإطار"),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("، ")
            ),
            None => "لم يكتمل الفحص: لم تُقرأ إطارات اللعبة".to_string(),
        };
        let answer = match self.feels_different {
            Some(true) => "نعم",
            Some(false) => "لا",
            None => "لم يُجب",
        };
        format!(
            "<!doctype html><html lang=\"ar\" dir=\"rtl\"><meta charset=\"utf-8\">\
             <title>{title}</title>\
             <body style=\"font-family:Segoe UI,Tahoma,sans-serif;max-width:760px;margin:32px auto\">\
             <h1>{title}</h1><p>اللعبة: {game}</p>\
             <table border=\"1\" cellpadding=\"6\" style=\"border-collapse:collapse\">\
             <tr><th></th><th>{without}</th><th>{with}</th>{low_head}</tr>\
             {fps}{low}{sd}{mode}{modes}{plate}</table>\
             <p><b>النتيجة {with}:</b> {on}</p>{low_impact}\
             <p><b>هل تحس بفرق في النعومة؟</b> {answer}</p></body></html>",
            low_head = if overlay { "<th>بالوضع الخفيف</th>" } else { "" },
            game = escape(&self.game),
            fps = row("متوسط الإطارات", &|s| format!("{:.1}", s.fps)),
            low = row("أدنى 1%", &|s| format!("{:.1}", s.low)),
            sd = row("تذبذب زمن الإطار (ملي ثانية)", &|s| format!("{:.2}", s.frame_sd)),
            mode = row("طريقة العرض", &|s| escape(&s.mode)),
            modes = row("الثواني بحسب طريقة العرض", &|s| {
                s.modes
                    .iter()
                    .map(|(m, n)| format!("{}: {n}", escape(m)))
                    .collect::<Vec<_>>()
                    .join("<br>")
            }),
            plate = row(shown, &|s| {
                format!("{} من {}", s.plate_shown, s.seconds)
            }),
            on = result(&self.verdict),
            low_impact = if overlay {
                format!(
                    "<p><b>النتيجة بالوضع الخفيف:</b> {}</p>",
                    result(&self.low_impact_verdict)
                )
            } else {
                String::new()
            },
        )
    }

    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(dir.join("report.json"), json)?;
        std::fs::write(dir.join("report.html"), self.html())
    }
}

pub(super) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A message to the player, in Arabic, over the game.
pub(super) fn tell(text: &str, style: MESSAGEBOX_STYLE) -> i32 {
    // SAFETY: plain call; the strings live through it.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from("VANTA"),
            style | MB_RTLREADING | MB_RIGHT | MB_TOPMOST | MB_SETFOREGROUND,
        )
        .0
    }
}

/// Whether the installed VANTA runs (its single-instance mutex is
/// there): its own overlay would be over the game in both halves.
fn installed_runs() -> bool {
    let name = HSTRING::from(format!(
        "Local\\{}.SingleInstance",
        vanta_core::paths::INSTANCE
    ));
    // SAFETY: opens a named mutex only to see that it is there, and closes
    // it.
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) {
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            Err(_) => false,
        }
    }
}

/// The frame service's console run beside this program, under the name
/// `VANTA_FPS_INSTANCE` gives, ending when this process ends, what it
/// prints in `out`'s `frames.log`; none without the name or the program.
fn frame_service(out: &Path) -> Option<std::process::Child> {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;
    std::env::var_os(vanta_fps::INSTANCE_VAR).filter(|v| !v.is_empty())?;
    let program = std::env::current_exe()
        .ok()?
        .with_file_name("vanta-fps.exe");
    if !program.is_file() {
        return None;
    }
    let log = std::fs::create_dir_all(out)
        .and_then(|()| std::fs::File::create(out.join("frames.log")))
        .ok()?;
    let started = std::process::Command::new(program)
        .args(["--console", "--modes", "--while"])
        .arg(std::process::id().to_string())
        .stdout(log.try_clone().ok()?)
        .stderr(log)
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn();
    match started {
        Ok(child) => Some(child),
        Err(e) => {
            crate::log::error("overlay check: the frame service", &e);
            None
        }
    }
}

/// The game's process and its program's name, once there is one.
pub(super) type Player = Option<(u32, String)>;

/// Follows the game through the phases of `order` (as many as `phases` has
/// already are done): `turns` begins one, `there` says whether what it has
/// is there now, and how long the recorder has run on the processors by
/// now, 100 ns. Ends with the last, when VANTA is to quit, or when no game
/// came.
pub(super) fn follow(
    app: &super::App,
    order: &[Way],
    game: &mut Player,
    phases: &mut Vec<Phase>,
    turns: &dyn Fn(Way) -> Result<()>,
    there: &dyn Fn() -> (bool, Option<u64>),
) -> Result<()> {
    let seconds: Arc<Mutex<Vec<(u32, String, Second)>>> = Arc::default();
    let heard = Arc::clone(&seconds);
    let needs = Needs {
        frames: true,
        modes: true,
        ..Needs::default()
    };
    let _watch = sensors::watch_with(needs, move |r| {
        if let (Some(came), Ok(mut s)) = (second(&r.game), heard.lock()) {
            s.push(came);
        }
    });
    let started = Instant::now();
    let mut phase_at = Instant::now();
    // A second round of phases begins with one that is not there yet.
    let mut begins = !phases.is_empty();
    let (mut ran, mut read_at) = (there().1, Instant::now());
    loop {
        if !app.turn(Duration::from_millis(100))? {
            return Ok(());
        }
        let came: Vec<(u32, String, Second)> = seconds
            .lock()
            .map(|mut s| std::mem::take(&mut *s))
            .unwrap_or_default();
        for (pid, name, second) in came {
            let (plate, runs) = there();
            let took = match (ran, runs) {
                (Some(a), Some(b)) if b >= a => (b - a) as f64 / 1e5,
                _ => 0.0,
            };
            let recorder = took / read_at.elapsed().as_secs_f64().max(0.1);
            (ran, read_at) = (runs, Instant::now());
            let second = Second {
                plate,
                recorder,
                ..second
            };
            match game {
                None => {
                    *game = Some((pid, name));
                    begins = true;
                }
                Some((p, _)) if *p == pid => {
                    if let Some(phase) = phases.last_mut().filter(|_| !begins) {
                        phase.seconds.push(second);
                    }
                }
                Some(_) => {}
            }
        }
        if game.is_none() {
            if started.elapsed() > WAIT_FOR_GAME {
                return Ok(());
            }
            continue;
        }
        let way = phases.last().map_or(Way::Off, |p| p.way);
        let span = if way == Way::Settling {
            SETTLING
        } else {
            PHASE
        };
        if begins || phase_at.elapsed() >= span {
            begins = false;
            let Some(&next) = order.get(phases.len()) else {
                return Ok(());
            };
            turns(next)?;
            phases.push(Phase {
                way: next,
                seconds: Vec::new(),
            });
            phase_at = Instant::now();
        }
    }
}

/// A reading as a second of a phase, with whose it is.
fn second(game: &Game) -> Option<(u32, String, Second)> {
    let Game::Playing {
        fps,
        frame_ms,
        frame_sd,
        low,
        pid,
        exe,
        mode,
        ..
    } = game
    else {
        return None;
    };
    let name = exe.as_ref().and_then(|e| e.file_name());
    let second = Second {
        fps: *fps,
        frame_ms: *frame_ms,
        frame_sd: *frame_sd,
        low: *low,
        mode: *mode as u32,
        ..Second::default()
    };
    let name = name.map(|n| n.to_string_lossy().into_owned());
    Some((*pid, name.unwrap_or_default(), second))
}

/// Shows over the game what `way` has: the overlay under its rule, the
/// bar, or nothing.
fn show(app: &Rc<super::App>, subject: Subject, way: Way) -> Result<()> {
    match subject {
        Subject::Overlay => {
            super::overlay::try_rule(Some(way.rule()));
            app.set_overlay(way.overlay())
        }
        Subject::Bar => app.set_bar(way == Way::Bar),
        Subject::Capture => Ok(()),
    }
}

/// The user's own choices of what the check turns, put back when it ends.
struct Kept {
    dir: PathBuf,
    overlay: bool,
    island: bool,
    bar: bool,
}

impl Kept {
    fn new() -> Option<Self> {
        let dir = vanta_core::paths::data_dir()?;
        let mut s = vanta_core::settings::load_settings(&dir);
        let island = std::mem::replace(&mut s.island_enabled, false);
        // The plate is judged by itself, not inside the island.
        if island {
            if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
                crate::log::error("the self-test: the settings", &e);
            }
        }
        Some(Self {
            dir,
            overlay: s.overlay_enabled,
            island,
            bar: s.vanta_bar,
        })
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let mut s = vanta_core::settings::load_settings(&self.dir);
        let was = (self.overlay, self.island, self.bar);
        if (s.overlay_enabled, s.island_enabled, s.vanta_bar) == was {
            return;
        }
        (s.overlay_enabled, s.island_enabled, s.vanta_bar) = was;
        if let Err(e) = vanta_core::settings::persist_settings(&self.dir, &s) {
            crate::log::error("the self-test: the settings", &e);
        }
    }
}

/// How long the bar gets to go, and Windows' taskbar to come back, before
/// the check ends.
const BAR_GOES: Duration = Duration::from_secs(2);

/// The last question: about the way the game will be played, which is the
/// last minute's when the plate took it out of independent flip.
fn question(learned: Option<Compat>) -> &'static str {
    if learned == Some(Compat::LowImpact) {
        "في آخر دقيقة كانت الطبقة بالوضع الخفيف: تختفي وأنت تلعب.\n\
         هل حسيت فيها بفرق في النعومة عن اللعب بدون الطبقة؟"
    } else {
        "هل تحس بفرق في النعومة؟"
    }
}

/// The last word: where the report is.
pub(super) fn ended(out: &Path) {
    if !is_told() {
        tell(
            &format!("انتهى الفحص. التقرير في:\n{}", out.display()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

/// What the player is told first.
fn told(subject: Subject) -> &'static str {
    match subject {
        Subject::Overlay => {
            "افتح لعبتك بوضع «ملء الشاشة بلا حدود» والعب كالمعتاد.\n\
             يبدأ الفحص وحده لما تظهر اللعبة، ويأخذ 7 دقائق تقريباً: \
             نصف دقيقة أولى لا تُحسب، ثم طبقة الأداء تنطفئ دقيقة وتشتغل دقيقة، مرتين، \
             ثم تنطفئ دقيقة، ثم دقيقة أخيرة بالوضع الخفيف: تختفي الطبقة وأنت تلعب.\n\
             في الآخر نسألك سؤالاً واحداً."
        }
        Subject::Bar => {
            "افتح لعبتك بوضع «ملء الشاشة بلا حدود» والعب كالمعتاد.\n\
             يبدأ الفحص وحده لما تظهر اللعبة، ويأخذ 5 دقائق تقريباً: \
             نصف دقيقة أولى لا تُحسب، ثم شريط VANTA ينطفئ دقيقة ويشتغل دقيقة، مرتين. \
             لن تراه وأنت تلعب: يختفي ما دامت اللعبة تملأ الشاشة.\n\
             في الآخر نسألك سؤالاً واحداً."
        }
        Subject::Capture => {
            "افتح لعبة بوضع «ملء الشاشة بلا حدود» وقف في مكان ثابت لا يتغيّر فيه المشهد، \
             أو شغّل برنامج قياس الأداء.\n\
             يبدأ الفحص وحده لما تظهر اللعبة، ويأخذ 7 دقائق تقريباً: \
             نصف دقيقة أولى لا تُحسب، ثم دقيقة بلا تسجيل، ودقيقة والإعادة الفورية تعمل، \
             ودقيقة تسجيل، مرتين.\n\
             ما يُسجَّل يُحذف في آخر الفحص، ولا يخرج من جهازك."
        }
    }
}

/// Runs the check (see the module), the report in `out`.
pub fn run(subject: Subject, out: PathBuf) -> Result<()> {
    crate::i18n::set_language("ar");
    // The one that started it ends first.
    crate::backup::wait_for_the_one_before();
    while installed_runs() {
        if tell(
            "برنامج VANTA المثبّت يعمل الآن، وما يعرضه يفسد المقارنة.\n\
             أغلقه من أيقونته بجانب الساعة (خروج)، ثم اضغط «موافق».",
            MB_OKCANCEL | MB_ICONWARNING,
        ) == IDCANCEL.0
        {
            return Ok(());
        }
    }
    if !is_told() && tell(told(subject), MB_OKCANCEL | MB_ICONINFORMATION) == IDCANCEL.0 {
        return Ok(());
    }
    let _frames = frame_service(&out);
    if subject == Subject::Capture {
        return super::capture_check::run(&out);
    }
    let kept = Kept::new();
    super::App::start(super::settings::no_options(), Duration::from_secs(30))?;
    let Some(app) = super::App::running() else {
        return Ok(());
    };
    // However this ends, everything of VANTA's goes.
    let ends = Ends(Rc::clone(&app));
    app.set_overlay(false)?;
    let (mut game, mut phases) = (None, Vec::new());
    follow(
        &app,
        subject.order(),
        &mut game,
        &mut phases,
        &|way| match way {
            Way::Settling => Ok(()),
            _ => show(&app, subject, way),
        },
        &|| {
            let there = match subject {
                Subject::Overlay => super::overlay::window().is_some_and(|w| w.visible()),
                // It hides while a game fills its screen.
                _ => !super::bar::windows().is_empty(),
            };
            (there, None)
        },
    )?;
    match subject {
        Subject::Overlay => {
            app.set_overlay(false)?;
            super::overlay::try_rule(None);
        }
        Subject::Bar => {
            app.set_bar(false)?;
            let went = Instant::now();
            while went.elapsed() < BAR_GOES && app.turn(Duration::from_millis(100))? {}
        }
        Subject::Capture => {}
    }
    let played = game.is_some();
    let name = game.map(|g| g.1).unwrap_or_default();
    let mut report = Report::new(subject, &name, phases, None);
    report.feels_different = (played && !is_told())
        .then(|| tell(question(report.learned), MB_YESNO | MB_ICONQUESTION) == IDYES.0);
    if let (Some(Compat::LowImpact), Some(dir)) = (report.learned, vanta_core::paths::data_dir()) {
        let mut s = vanta_core::settings::load_settings(&dir);
        if s.overlay.learn(&name, Compat::LowImpact) {
            let _ = vanta_core::settings::persist_settings(&dir, &s);
        }
    }
    report.write(&out).map_err(|e| {
        windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string())
    })?;
    ended(&out);
    drop(ends);
    drop(kept);
    Ok(())
}

pub(super) struct Ends(pub(super) Rc<super::App>);

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phase(way: Way, fps: f64, sd: f64, mode: PresentMode) -> Phase {
        Phase {
            way,
            seconds: (0..60)
                .map(|_| Second {
                    fps,
                    frame_ms: 1_000.0 / fps,
                    frame_sd: sd,
                    low: fps * 0.8,
                    mode: mode as u32,
                    plate: way == Way::Plate,
                    ..Second::default()
                })
                .collect(),
        }
    }

    #[test]
    fn the_spread_of_all_frames_counts_each_seconds_mean() {
        // Two halves at 100 and 50 frames a second, each steady: the spread
        // is between the halves' frame times.
        let mut p = phase(Way::Off, 100.0, 0.0, PresentMode::HardwareIndependentFlip);
        for s in p.seconds.iter_mut().skip(30) {
            s.fps = 50.0;
            s.frame_ms = 20.0;
        }
        let s = summary(&[p], Way::Off).unwrap();
        // 25 seconds of 100 frames at 10 ms and 30 of 50 at 20 ms.
        let (n1, n2) = (2_500.0f64, 1_500.0f64);
        let mean = (n1 * 10.0 + n2 * 20.0) / (n1 + n2);
        let sd = ((n1 * 100.0 + n2 * 400.0) / (n1 + n2) - mean * mean).sqrt();
        assert!((s.frame_sd - sd).abs() < 1e-9, "{} {sd}", s.frame_sd);
        assert_eq!(s.seconds, 55);
    }

    #[test]
    fn the_first_seconds_of_a_phase_are_left_out() {
        let mut p = phase(Way::Plate, 144.0, 1.0, PresentMode::ComposedFlip);
        for s in p.seconds.iter_mut().take(SETTLE) {
            s.fps = 10.0;
            s.low = 1.0;
        }
        for s in p.seconds.iter_mut().take(LOW_SPAN) {
            s.low = 1.0;
        }
        let s = summary(&[p], Way::Plate).unwrap();
        assert!((s.fps - 144.0).abs() < 1e-9);
        assert!((s.low - 144.0 * 0.8).abs() < 1e-9);
        assert_eq!(s.present, PresentMode::ComposedFlip);
        assert!(summary(&[], Way::Plate).is_none());
    }

    #[test]
    fn the_overlay_passes_within_the_plans_bounds() {
        let flip = PresentMode::HardwareIndependentFlip;
        let phases = vec![
            phase(Way::Off, 144.0, 1.00, flip),
            phase(Way::Plate, 143.6, 1.02, flip),
            phase(Way::Off, 144.0, 1.00, flip),
            phase(Way::Plate, 143.6, 1.02, flip),
        ];
        let r = Report::new(Subject::Overlay, "game.exe", phases.clone(), Some(false));
        let v = r.verdict.clone().unwrap();
        assert!(v.passed, "{v:?}");
        assert_eq!(r.learned, Some(Compat::Topmost));
        // A rate 1 % lower fails.
        let mut slower = phases.clone();
        for p in slower.iter_mut().filter(|p| p.way == Way::Plate) {
            *p = phase(Way::Plate, 142.5, 1.0, flip);
        }
        assert!(
            !Report::new(Subject::Overlay, "game.exe", slower, None)
                .verdict
                .unwrap()
                .passed
        );
        // Composed with the plate: failed, and the game learns Low-impact.
        let mut composed = phases;
        for p in composed.iter_mut().filter(|p| p.way == Way::Plate) {
            *p = phase(Way::Plate, 144.0, 1.0, PresentMode::ComposedFlip);
        }
        let r = Report::new(Subject::Overlay, "game.exe", composed, Some(true));
        let v = r.verdict.clone().unwrap();
        assert!(!v.passed && !v.same_mode);
        assert_eq!(r.learned, Some(Compat::LowImpact));
        let html = r.html();
        assert!(html.contains("غير ناجح") && html.contains("نعم"));
    }

    #[test]
    fn the_settling_half_minute_is_left_out_and_low_impact_is_judged_apart() {
        let flip = PresentMode::HardwareIndependentFlip;
        let composed = PresentMode::ComposedFlip;
        // The game loads while it settles: slow, its mode not read yet.
        let mut settling = phase(Way::Settling, 20.0, 9.0, PresentMode::Unknown);
        settling.seconds.truncate(30);
        let mut phases = vec![settling];
        for &way in &ORDER[1..] {
            let mode = if way == Way::Plate { composed } else { flip };
            phases.push(phase(way, 144.0, 1.0, mode));
        }
        // A second of the plate's that told no mode.
        phases[2].seconds[30].mode = 0;
        // The pointer let go for a second of the last minute.
        phases[6].seconds[40].plate = true;
        let r = Report::new(Subject::Overlay, "game.exe", phases, Some(false));
        let off = r.off.clone().unwrap();
        assert!((off.fps - 144.0).abs() < 1e-9);
        assert_eq!(off.seconds, 3 * (60 - SETTLE));
        // The plate takes the game out of independent flip.
        assert!(!r.verdict.clone().unwrap().passed);
        assert_eq!(r.learned, Some(Compat::LowImpact));
        let on = r.on.clone().unwrap();
        assert_eq!(on.present, composed);
        assert_eq!(
            on.modes,
            vec![
                (composed.name().to_string(), 2 * (60 - SETTLE) - 1),
                ("Unknown".to_string(), 1)
            ]
        );
        assert_eq!(on.plate_shown, on.seconds);
        // Hidden under Low-impact, it does not.
        assert!(r.low_impact_verdict.clone().unwrap().passed);
        let low = r.low_impact.clone().unwrap();
        assert_eq!(low.present, flip);
        assert_eq!((low.plate_shown, low.seconds), (1, 60 - SETTLE));
        let html = r.html();
        assert!(html.contains("بالوضع الخفيف") && html.contains("ناجح: لا تغيّر"));
        assert!(html.contains("Unknown: 1") && html.contains("1 من 55"));
    }

    #[test]
    fn each_phase_has_its_rule_and_the_question_is_of_the_rule_learned() {
        assert_eq!(ORDER[6], Way::LowImpact);
        assert_eq!(Way::LowImpact.rule(), Compat::LowImpact);
        // The plate's minutes show it whatever rule the game had.
        assert_eq!(Way::Plate.rule(), Compat::Topmost);
        assert!(Way::Plate.overlay() && Way::LowImpact.overlay());
        assert!(!Way::Off.overlay() && !Way::Settling.overlay());
        assert!(question(Some(Compat::LowImpact)).contains("الوضع الخفيف"));
        assert!(!question(Some(Compat::Topmost)).contains("الخفيف"));
        assert!(!question(None).contains("الخفيف"));
    }

    #[test]
    fn the_bar_is_judged_as_the_plate_is() {
        let flip = PresentMode::HardwareIndependentFlip;
        let run = |with: PresentMode| {
            let phases = BAR_ORDER
                .map(|way| {
                    let mode = if way == Way::Bar { with } else { flip };
                    phase(way, 144.0, 1.0, mode)
                })
                .to_vec();
            Report::new(Subject::Bar, "game.exe", phases, Some(false))
        };
        let r = run(flip);
        assert!(r.verdict.clone().unwrap().passed);
        assert_eq!(r.on.clone().unwrap().seconds, 2 * (60 - SETTLE));
        // Nothing of the overlay's is judged or learned.
        assert!(r.low_impact.is_none() && r.learned.is_none());
        let html = r.html();
        assert!(html.contains("مع الشريط") && !html.contains("الطبقة"));
        assert!(!html.contains("الوضع الخفيف"));
        assert!(!run(PresentMode::ComposedFlip).verdict.unwrap().passed);
    }

    #[test]
    fn the_arguments_say_which_check_and_where() {
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            asked(&args(&["bar", r"D:\checks\bar", BACK])),
            Some((Subject::Bar, PathBuf::from(r"D:\checks\bar"), true))
        );
        assert_eq!(
            asked(&args(&["overlay", "out"])),
            Some((Subject::Overlay, PathBuf::from("out"), false))
        );
        assert_eq!(
            asked(&args(&["bar"])),
            Some((Subject::Bar, PathBuf::from("."), false))
        );
        assert_eq!(asked(&args(&["else", "out"])), None);
        assert_eq!(asked(&[]), None);
    }

    #[test]
    fn a_check_without_frames_says_so() {
        let r = Report::new(Subject::Overlay, "", Vec::new(), None);
        assert!(r.verdict.is_none() && r.learned.is_none());
        assert!(r.html().contains("لم يكتمل الفحص"));
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains("\"verdict\":null"));
    }
}
