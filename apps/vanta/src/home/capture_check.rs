//! What a recording costs a game (`08` §4 T2): with a game in front, on a
//! scene that stays as it is, a minute without a recorder, one with the
//! instant replay kept and one with a recording running, twice; then a
//! test recording says whether any picture was lost while the game had the
//! graphics card. Who has another program's instant replay (NVIDIA's) may
//! then turn it on, and it is measured in the same way: `08` §2 asks that
//! VANTA take no more than half a percent of the frames above it.
//!
//! [`super::overlay_check`] runs it (`vanta.exe --self-test capture
//! <folder>`) and measures the frames; the report is `report.json`, and
//! `report.html` in Arabic. What is recorded goes to a folder of the
//! check's own, and is deleted at its end.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Serialize;
use vanta_core::settings::Settings;
use windows::core::Result;
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONQUESTION, MB_YESNO};

use super::capture_replay::ALWAYS;
use super::overlay_check::{
    ended, escape, follow, summary, tell, verdict, Ends, Phase, Player, Second, Summary, Verdict,
    Way,
};
use super::App;
use crate::recorder::{Ask, State};
use crate::recorder_host;

/// The phases, in order, from when the game is there.
pub const ORDER: [Way; 7] = [
    Way::Settling,
    Way::Off,
    Way::Replay,
    Way::Record,
    Way::Off,
    Way::Replay,
    Way::Record,
];
/// And those with another program's replay on, when there is one: the
/// first as the game goes back to the front.
const OTHER: [Way; 2] = [Way::Settling, Way::Other];
/// VANTA may take so much more of the frames than the other, in points of
/// a percent (`08` §2).
const ABOVE: f64 = 0.5;
/// The recorder is to run in so much of its minutes, percent.
const RAN: f64 = 90.0;
/// How long the recorder gets to have its file whole.
const ENDS: Duration = Duration::from_secs(30);
/// Where it records to, in the report's folder.
const CLIPS: &str = "clips";

/// One way against the game alone.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cost {
    pub way: Way,
    pub frames: Summary,
    /// The changes with it, percent.
    pub against: Verdict,
    /// The recorder's share of one processor, percent.
    pub recorder: f64,
    /// The share of its seconds in which it ran, percent.
    pub ran: f64,
}

/// What the test recording came to.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Test {
    pub fps: f32,
    pub missed: u32,
    /// How far the sound was from its picture, milliseconds.
    pub off_ms: Option<f32>,
    pub codec: String,
    pub size: (u32, u32),
    pub hdr: bool,
    /// The processor encoded it.
    pub software: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub check: &'static str,
    pub version: &'static str,
    pub game: String,
    pub phases: Vec<Phase>,
    pub off: Option<Summary>,
    pub costs: Vec<Cost>,
    pub test: std::result::Result<Test, String>,
    /// All of it: read by the page that starts the check.
    pub verdict: Option<Passed>,
}

/// What `08` asks, one by one.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Passed {
    /// The recorder ran in the minutes that are its own.
    pub ran: bool,
    /// The game's frames reach the screen as without a recorder.
    pub same_mode: bool,
    pub none_missed: bool,
    /// No more than the other program's cost; nothing: there is none to
    /// compare with.
    pub cheap: Option<bool>,
    pub passed: bool,
}

/// `way`'s seconds that count, and what they came to.
fn cost(phases: &[Phase], off: &Summary, way: Way) -> Option<Cost> {
    let frames = summary(phases, way)?;
    let kept: Vec<&Second> = phases
        .iter()
        .filter(|p| p.way == way)
        .flat_map(|p| p.seconds.iter().skip(super::overlay_check::SETTLE))
        .collect();
    let mean = |of: &dyn Fn(&Second) -> f64| {
        kept.iter().map(|s| of(s)).sum::<f64>() / kept.len().max(1) as f64
    };
    Some(Cost {
        way,
        against: verdict(off, &frames),
        recorder: mean(&|s| s.recorder),
        ran: mean(&|s| if s.plate { 100.0 } else { 0.0 }),
        frames,
    })
}

impl Report {
    pub fn new(game: &str, phases: Vec<Phase>, test: std::result::Result<Test, String>) -> Self {
        let off = summary(&phases, Way::Off);
        let costs: Vec<Cost> = off.as_ref().map_or_else(Vec::new, |off| {
            [Way::Replay, Way::Record, Way::Other]
                .into_iter()
                .filter_map(|way| cost(&phases, off, way))
                .collect()
        });
        let ours: Vec<&Cost> = costs.iter().filter(|c| c.way != Way::Other).collect();
        let verdict = (ours.len() == 2).then(|| {
            let ran = ours.iter().all(|c| c.ran >= RAN);
            let same_mode = ours.iter().all(|c| c.against.same_mode);
            let none_missed = test.as_ref().is_ok_and(|t| t.missed == 0);
            let cheap = costs.iter().find(|c| c.way == Way::Other).map(|other| {
                // A replay against a replay.
                ours[0].against.fps >= other.against.fps - ABOVE
            });
            Passed {
                ran,
                same_mode,
                none_missed,
                cheap,
                passed: ran && same_mode && none_missed && cheap != Some(false),
            }
        });
        Self {
            check: "T2 capture cost",
            version: env!("CARGO_PKG_VERSION"),
            game: game.to_owned(),
            phases,
            off,
            costs,
            test,
            verdict,
        }
    }

    /// The Arabic summary.
    pub fn html(&self) -> String {
        const TITLE: &str = "فحص تكلفة التسجيل";
        let name = |way: Way| match way {
            Way::Replay => "الإعادة الفورية",
            Way::Record => "التسجيل",
            _ => "إعادة البرنامج الآخر",
        };
        let heads: String = self
            .costs
            .iter()
            .map(|c| format!("<th>{}</th>", name(c.way)))
            .collect();
        let row = |title: &str, off: String, of: &dyn Fn(&Cost) -> String| {
            let cells: String = self
                .costs
                .iter()
                .map(|c| format!("<td dir=\"ltr\">{}</td>", of(c)))
                .collect();
            format!("<tr><th>{title}</th><td dir=\"ltr\">{off}</td>{cells}</tr>")
        };
        let alone =
            |of: &dyn Fn(&Summary) -> String| self.off.as_ref().map_or_else(String::new, of);
        let with = |value: f64, change: f64| format!("{value:.1} ({change:+.1}%)");
        let rows = [
            row(
                "متوسط الإطارات",
                alone(&|s| format!("{:.1}", s.fps)),
                &|c| with(c.frames.fps, c.against.fps),
            ),
            row("أدنى 1%", alone(&|s| format!("{:.1}", s.low)), &|c| {
                with(c.frames.low, c.against.low)
            }),
            row("طريقة العرض", alone(&|s| escape(&s.mode)), &|c| {
                escape(&c.frames.mode)
            }),
            row(
                "المسجّل من نواة واحدة",
                String::new(),
                &|c| {
                    if c.way == Way::Other {
                        String::new()
                    } else {
                        format!("{:.1}%", c.recorder)
                    }
                },
            ),
        ]
        .concat();
        let test = match &self.test {
            Ok(t) => format!(
                "تسجيل التجربة: <span dir=\"ltr\">{:.1}</span> إطار في الثانية، والإطارات الضائعة {}{}",
                t.fps,
                t.missed,
                t.off_ms.map_or_else(String::new, |ms| format!(
                    "، وبين الصوت والصورة <span dir=\"ltr\">{ms:.0}</span> ملي ثانية"
                )),
            ),
            Err(why) => format!("تسجيل التجربة لم ينجح: {}", escape(why)),
        };
        let result = match &self.verdict {
            None => "لم يكتمل الفحص: لم تُقرأ إطارات اللعبة".to_owned(),
            Some(v) if v.passed && v.cheap.is_none() => {
                "ناجح: لا تتغيّر طريقة عرض اللعبة ولا يضيع إطار (ولا يوجد ما نقارن التكلفة به)"
                    .to_owned()
            }
            Some(v) if v.passed => {
                "ناجح: لا تتغيّر طريقة عرض اللعبة، ولا يضيع إطار، ولا يكلّف أكثر من البرنامج الآخر"
                    .to_owned()
            }
            Some(v) => {
                let why = [
                    (!v.ran).then_some("لم يعمل المسجّل في دقائقه"),
                    (!v.same_mode).then_some("تغيّرت طريقة عرض اللعبة"),
                    (!v.none_missed).then_some("ضاعت إطارات من التسجيل"),
                    (v.cheap == Some(false)).then_some("يكلّف أكثر من البرنامج الآخر"),
                ];
                let why: Vec<&str> = why.into_iter().flatten().collect();
                format!("غير ناجح: {}", why.join("، "))
            }
        };
        format!(
            "<!doctype html><html lang=\"ar\" dir=\"rtl\"><meta charset=\"utf-8\">\
             <title>{TITLE}</title>\
             <body style=\"font-family:Segoe UI,Tahoma,sans-serif;max-width:760px;margin:32px auto\">\
             <h1>{TITLE}</h1><p>اللعبة: {game}</p>\
             <table border=\"1\" cellpadding=\"6\" style=\"border-collapse:collapse\">\
             <tr><th></th><th>بلا تسجيل</th>{heads}</tr>{rows}</table>\
             <p>{test}</p><p><b>النتيجة:</b> {result}</p></body></html>",
            game = escape(&self.game),
        )
    }

    fn write(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(dir.join("report.json"), json)?;
        std::fs::write(dir.join("report.html"), self.html())
    }
}

/// What the check turns of the user's own choices: `from`'s, in `to`.
fn put(from: &Settings, to: &mut Settings) {
    to.capture_replay = from.capture_replay;
    to.capture_when.clone_from(&from.capture_when);
    to.capture_folder.clone_from(&from.capture_folder);
    to.capture_countdown = from.capture_countdown;
    to.capture_record_auto = from.capture_record_auto;
    to.capture_quiet = from.capture_quiet;
    to.overlay_enabled = from.overlay_enabled;
    to.vanta_bar = from.vanta_bar;
}

/// The settings while it runs, and what was before once it ends.
struct Turned {
    dir: PathBuf,
    before: Settings,
}

impl Turned {
    /// Nothing over the game, and nothing recorded, into `clips` once it is.
    fn new(clips: &Path) -> Option<Self> {
        let dir = vanta_core::paths::data_dir()?;
        let before = vanta_core::settings::load_settings(&dir);
        let it = Self { dir, before };
        it.change(|s| {
            s.capture_replay = false;
            s.capture_when = ALWAYS.into();
            s.capture_folder = clips.to_string_lossy().into_owned();
            s.capture_countdown = 0;
            s.capture_record_auto = false;
            s.capture_quiet = false;
            s.overlay_enabled = false;
            s.vanta_bar = false;
        });
        Some(it)
    }

    fn change(&self, f: impl FnOnce(&mut Settings)) {
        let mut s = vanta_core::settings::load_settings(&self.dir);
        f(&mut s);
        if let Err(e) = vanta_core::settings::persist_settings(&self.dir, &s) {
            crate::log::error("the self-test: the settings", &e);
        }
        recorder_host::settings_changed();
    }

    /// Has the recorder do what `way` has.
    fn turn(&self, way: Way) {
        self.change(|s| s.capture_replay = way == Way::Replay);
        let records = recorder_host::status().state == State::Recording;
        if records != (way == Way::Record) {
            recorder_host::ask(Ask::Record);
        }
    }
}

impl Drop for Turned {
    fn drop(&mut self) {
        let before = std::mem::take(&mut self.before);
        self.change(|s| put(&before, s));
    }
}

/// Has VANTA go on until `there`, or for `long`.
fn until(app: &App, long: Duration, there: impl Fn() -> bool) -> Result<bool> {
    let end = Instant::now() + long;
    while !there() {
        if Instant::now() >= end || !app.turn(Duration::from_millis(100))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A recording of a few seconds with the settings' own options, and
/// whether each of its pictures came.
fn test(app: &App) -> Result<std::result::Result<Test, String>> {
    let (says, hears) = mpsc::channel();
    let started = std::thread::Builder::new().spawn(move || {
        let able = super::capture_video::ask().unwrap_or_default();
        let options = super::capture_host::wish(&super::capture_page::saved(), &able).options;
        let _ = says.send(recorder_host::test(&options));
    });
    if let Err(e) = started {
        return Ok(Err(e.to_string()));
    }
    let came = std::cell::RefCell::new(None);
    until(app, Duration::from_secs(90), || {
        if let Ok(t) = hears.try_recv() {
            *came.borrow_mut() = Some(t);
        }
        came.borrow().is_some()
    })?;
    Ok(match came.into_inner() {
        None => Err("it did not end".into()),
        Some(Err(e)) => Err(format!("{e:?}")),
        Some(Ok(t)) => Ok(Test {
            fps: t.video.fps,
            missed: t.video.missed,
            off_ms: t.off,
            codec: format!("{:?}", t.made.codec),
            size: (t.made.width, t.made.height),
            hdr: t.made.hdr,
            software: t.made.software,
        }),
    })
}

/// Runs the check once the player was told of it, its report in `out`.
pub(super) fn run(out: &Path) -> Result<()> {
    let clips = out.join(CLIPS);
    let mine = !clips.exists();
    let turned = Turned::new(&clips);
    App::start(super::settings::no_options(), Duration::from_secs(30))?;
    let (Some(app), Some(turned)) = (App::running(), turned) else {
        return Ok(());
    };
    let ends = Ends(Rc::clone(&app));
    // What it says of its files is not shown.
    super::capture_host::start(Box::new(|| {}));
    let (mut game, mut phases): (Player, Vec<Phase>) = (None, Vec::new());
    let turns = |way| {
        if way != Way::Settling {
            turned.turn(way);
        }
        Ok(())
    };
    let there = || {
        let state = recorder_host::status().state;
        let runs = matches!(state, State::Keeping | State::Recording);
        let ran = recorder_host::process().and_then(crate::sensors::cpu_time);
        (runs, ran)
    };
    follow(&app, &ORDER, &mut game, &mut phases, &turns, &there)?;
    turned.turn(Way::Off);
    until(&app, ENDS, || recorder_host::process().is_none())?;
    let mut tested = Err("no game".to_owned());
    if game.is_some() {
        tested = test(&app)?;
        let asks = "عندك إعادة فورية من برنامج آخر، مثل NVIDIA App أو GeForce Experience؟\n\
                    إذا تبي نقارن به شغّل الإعادة الفورية فيه الآن (Alt+Shift+F10)، ثم ارجع للعبة واضغط «نعم».\n\
                    يأخذ دقيقة ونصف. إذا ما عندك اضغط «لا».";
        if tell(asks, MB_YESNO | MB_ICONQUESTION) == IDYES.0 {
            let mut order: Vec<Way> = phases.iter().map(|p| p.way).collect();
            order.extend(OTHER);
            follow(&app, &order, &mut game, &mut phases, &turns, &there)?;
        }
    }
    let name = game.map(|g| g.1).unwrap_or_default();
    let report = Report::new(&name, phases, tested);
    recorder_host::stop();
    drop(ends);
    drop(turned);
    // What was recorded for the check goes with it.
    if mine && clips.is_dir() {
        if let Err(e) = std::fs::remove_dir_all(&clips) {
            crate::log::error("the self-test: its recordings", &e);
        }
    }
    report.write(out).map_err(|e| {
        windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string())
    })?;
    ended(out);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_fps::PresentMode;

    const FLIP: PresentMode = PresentMode::HardwareIndependentFlip;

    fn phase(way: Way, fps: f64, mode: PresentMode) -> Phase {
        let second = Second {
            fps,
            frame_ms: 1_000.0 / fps,
            frame_sd: 0.4,
            low: fps * 0.8,
            mode: mode as u32,
            plate: way != Way::Off,
            recorder: 4.0,
        };
        Phase {
            way,
            seconds: vec![second; 60],
        }
    }

    fn whole(missed: u32) -> std::result::Result<Test, String> {
        Ok(Test {
            fps: 60.0,
            missed,
            off_ms: Some(4.0),
            codec: "Hevc".into(),
            size: (2560, 1440),
            hdr: false,
            software: false,
        })
    }

    /// The game at 100, 98 with the replay, 97 with a recording.
    fn phases() -> Vec<Phase> {
        ORDER
            .iter()
            .map(|&way| match way {
                Way::Replay => phase(way, 98.0, FLIP),
                Way::Record => phase(way, 97.0, FLIP),
                _ => phase(way, 100.0, FLIP),
            })
            .collect()
    }

    #[test]
    fn each_way_is_held_against_the_game_alone() {
        let r = Report::new("game.exe", phases(), whole(0));
        let changes: Vec<(Way, i32)> = r
            .costs
            .iter()
            .map(|c| (c.way, c.against.fps.round() as i32))
            .collect();
        assert_eq!(changes, [(Way::Replay, -2), (Way::Record, -3)]);
        assert!((r.costs[0].recorder - 4.0).abs() < 1e-9 && r.costs[0].ran > 99.0);
        // There is nothing to say whether it is cheap.
        let v = r.verdict.clone().unwrap();
        assert!(v.passed && v.cheap.is_none(), "{v:?}");
        let html = r.html();
        assert!(html.contains("98.0 (-2.0%)") && html.contains("ناجح: لا تتغيّر"));
    }

    #[test]
    fn it_may_cost_what_the_others_does_and_half_a_point() {
        let with = |other: f64| {
            let mut all = phases();
            all.push(phase(Way::Settling, 20.0, PresentMode::ComposedFlip));
            all.push(phase(Way::Other, other, FLIP));
            Report::new("game.exe", all, whole(0)).verdict.unwrap()
        };
        assert_eq!(with(98.4).cheap, Some(true));
        assert_eq!(with(96.0).cheap, Some(true));
        let dear = with(99.0);
        assert!(dear.cheap == Some(false) && !dear.passed);
    }

    #[test]
    fn a_lost_picture_or_another_way_to_the_screen_fails_it() {
        let lost = Report::new("game.exe", phases(), whole(3));
        assert!(!lost.verdict.clone().unwrap().passed);
        assert!(lost.html().contains("ضاعت إطارات"));
        assert!(
            !Report::new("g", phases(), Err("no".into()))
                .verdict
                .unwrap()
                .passed
        );
        let mut all = phases();
        all[3] = phase(Way::Record, 97.0, PresentMode::ComposedFlip);
        all[6] = phase(Way::Record, 97.0, PresentMode::ComposedFlip);
        let v = Report::new("game.exe", all, whole(0)).verdict.unwrap();
        assert!(!v.same_mode && !v.passed);
        // It ended before both had their minute.
        assert!(Report::new("game.exe", phases()[..3].to_vec(), whole(0))
            .verdict
            .is_none());
        assert!(Report::new("", Vec::new(), Err("no game".into()))
            .html()
            .contains("لم يكتمل"));
    }

    /// Nothing had started the recorder, and its minutes, as good as those
    /// without one, passed.
    #[test]
    fn a_recorder_that_did_not_run_fails_it() {
        let mut all = phases();
        for s in &mut all[2].seconds {
            s.plate = false;
        }
        let r = Report::new("game.exe", all, whole(0));
        let v = r.verdict.clone().unwrap();
        assert!(!v.ran && !v.passed, "{v:?}");
        assert!(r.html().contains("لم يعمل المسجّل"));
        let all = Report::new("game.exe", phases(), whole(0));
        assert!(all.verdict.unwrap().ran);
    }

    #[test]
    fn what_it_turned_is_put_back() {
        let mut his = Settings::default();
        his.capture_replay = true;
        his.capture_when = "games".into();
        his.capture_folder = r"D:\Clips".into();
        his.capture_countdown = 3;
        his.vanta_bar = true;
        his.capture_cq = 31;
        let mut now = his.clone();
        put(&Settings::default(), &mut now);
        now.capture_cq = 27;
        put(&his, &mut now);
        // And nothing else of it.
        assert_eq!(now.capture_cq, 27);
        now.capture_cq = his.capture_cq;
        assert_eq!(
            serde_json::to_string(&now).unwrap(),
            serde_json::to_string(&his).unwrap()
        );
    }
}
