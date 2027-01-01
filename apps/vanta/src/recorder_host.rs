//! Runs `vanta-capture.exe` as [`crate::recorder`] decides (`05` C5): one
//! thread that sleeps until a shortcut, a change of the settings, another
//! program in front, or a word from the recorder.
//!
//! The recorder ends by itself when this program does: its input closes.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vanta_capture::codec::Able;
use vanta_capture::film;
use vanta_capture::protocol::{Command, Event, Options, Running, Tested, Trim, MEND, SHOT, TEST};
use vanta_capture::sound::Voice;
use vanta_capture::source::{Pin, Source};
use vanta_capture::win::screens;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::hub;
use crate::lock_ext::LockSafe;
use crate::recorder::{Ask, Do, Front, News, Recorder, Shown, State, Wish};

/// The program that records, beside this one.
pub const PROGRAM: &str = "vanta-capture.exe";

/// How long a recorder that is ended has to finish what it writes (a long
/// recording's index).
const TO_END: Duration = Duration::from_secs(20);

/// What the page, the panel and the tray show.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Status {
    pub state: State,
    pub made: Option<Running>,
    /// Since when it is recorded, the pauses left out.
    pub since: Option<Instant>,
    /// Since when the recording is paused.
    pub paused: Option<Instant>,
    /// When the recording begins that is counted down to.
    pub counts: Option<Instant>,
    /// The PC's sound and the microphone are out of the videos.
    pub muted: [bool; 2],
    /// Clips are still saved as before the last change of the files'
    /// settings.
    pub waits: bool,
}

impl Status {
    /// How long the recording is by now.
    pub fn recorded(&self) -> Option<Duration> {
        let now = self.paused.unwrap_or_else(Instant::now);
        Some(now.saturating_duration_since(self.since?))
    }

    /// The time of a recording that is `state` at `now`, when it was as
    /// `self` until then: since when it runs, and since when it is paused.
    fn times(&self, state: State, now: Instant) -> (Option<Instant>, Option<Instant>) {
        if !matches!(state, State::Recording | State::Held) {
            return (None, None);
        }
        let since = self.since.unwrap_or(now);
        match (state, self.paused) {
            (State::Held, at) => (Some(since), at.or(Some(now))),
            // It goes on: the pause is no part of it.
            (_, Some(at)) => (Some(since + now.saturating_duration_since(at)), None),
            (_, None) => (Some(since), None),
        }
    }
}

/// Reads what the settings ask for, on a card with these encoders.
pub type Wishes = dyn Fn(&[Able]) -> Wish + Send;

/// What the app does for the recorder's thread, which calls it.
pub struct Hooks {
    pub wish: Box<Wishes>,
    /// What the user chose to capture.
    pub pin: Box<dyn Fn() -> Pin + Send>,
    /// The user is to be told this. Also from other threads.
    pub shown: Arc<dyn Fn(Shown) + Send + Sync>,
    /// [`status`] is other than it was.
    pub changed: Box<dyn Fn() + Send>,
}

enum Msg {
    Ask(Ask),
    /// The settings may have changed.
    Settings,
    Front(hub::Front),
    Gone(u32),
    /// The recorder started as this number says something, or ended.
    Said(u32, Event),
    Ended(u32),
    Stop,
}

struct Host {
    to: Sender<Msg>,
    /// The loudest each sound was since it was asked ([`levels`]).
    levels: [f32; 2],
    status: Status,
    taken: Option<Source>,
    through: Receiver<()>,
}

static HOST: Mutex<Option<Host>> = Mutex::new(None);

thread_local! {
    static FAKE: std::cell::Cell<Option<Status>> = const { std::cell::Cell::new(None) };
    static HEARD: std::cell::Cell<Option<[f32; 2]>> = const { std::cell::Cell::new(None) };
    static ASKED: std::cell::RefCell<Option<Vec<Ask>>> = const { std::cell::RefCell::new(None) };
}

/// Tests: this is the status here.
pub fn use_fake(status: Option<Status>) {
    FAKE.with(|f| f.set(status));
}

/// Tests: so loud are the PC and the microphone.
pub fn use_fake_levels(levels: Option<[f32; 2]>) {
    HEARD.with(|h| h.set(levels));
}

/// Tests: what this thread asks is kept from now on, and no recorder hears
/// it; what it asked since the last time.
pub fn keep_asks() -> Vec<Ask> {
    ASKED.with(|a| a.borrow_mut().replace(Vec::new()).unwrap_or_default())
}

/// How things are now; everything off before [`start`].
pub fn status() -> Status {
    if let Some(fake) = FAKE.with(std::cell::Cell::get) {
        return fake;
    }
    let host = HOST.lock_safe();
    host.as_ref().map(|h| h.status).unwrap_or_default()
}

/// What is recorded, or will be once the seconds are counted down.
pub fn source() -> Option<Source> {
    HOST.lock_safe().as_ref()?.taken.clone()
}

/// The capture panel is over what is captured.
static OVER: AtomicBool = AtomicBool::new(false);

/// The panel opens over the program in front, or closes: meanwhile that
/// program counts as in front still.
pub fn panel_over(on: bool) {
    OVER.store(on, Ordering::Relaxed);
    if !on {
        tell(Msg::Front(hub::front()));
    }
}

/// False before [`start`].
fn tell(msg: Msg) -> bool {
    let host = HOST.lock_safe();
    host.as_ref().is_some_and(|h| h.to.send(msg).is_ok())
}

pub fn ask(ask: Ask) -> bool {
    let kept = ASKED.with(|a| {
        let mut kept = a.borrow_mut();
        kept.as_mut().map(|k| k.push(ask.clone()))
    });
    kept.is_some() || tell(Msg::Ask(ask))
}

/// How loud the PC's sound and the microphone were since the last time, 0
/// to 1; nothing: they are not listened to ([`Ask::Meters`]).
pub fn levels() -> Option<[f32; 2]> {
    if let Some(heard) = HEARD.with(std::cell::Cell::get) {
        return Some(heard);
    }
    let mut host = HOST.lock_safe();
    let host = host.as_mut()?;
    host.status.made?;
    Some(std::mem::take(&mut host.levels))
}

/// Why a test recording has no figures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoTest {
    /// The drive is nearly full, or too slow.
    Drive,
    /// The recorder's own words, for the log.
    Failed(String),
}

/// Has a recorder of its own make a test recording with these options, and
/// says what it came to. It takes as long as that ([`TEST_SECS`]) and a
/// little more: on a thread.
///
/// [`TEST_SECS`]: vanta_capture::protocol::TEST_SECS
pub fn test(options: &Options) -> Result<Tested, NoTest> {
    let failed = |e: &dyn std::fmt::Display| NoTest::Failed(e.to_string());
    // Its input stays open: the recorder ends by itself.
    let mut child = program(options)
        .and_then(|mut p| p.arg(TEST).arg("1").spawn())
        .map_err(|e| failed(&e))?;
    let input = child.stdin.take();
    let output = child.stdout.take();
    let mut why = NoTest::Failed("it said nothing".into());
    let mut tested = None;
    if let Some(output) = output {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            match Event::parse(&line) {
                Some(Event::Tested(t)) => tested = Some(t),
                Some(Event::Full(_) | Event::Slow(_)) => why = NoTest::Drive,
                Some(Event::Error(e)) if why != NoTest::Drive => why = NoTest::Failed(e),
                _ => {}
            }
        }
    }
    drop(input);
    let _ = child.wait();
    tested.ok_or(why)
}

/// Has a recorder of its own cut a part out of a video: true when it
/// begins at the very picture asked for. It may take a while: on a thread.
pub fn trim(ask: &Trim) -> Result<bool, String> {
    let words = |e: std::io::Error| e.to_string();
    let exe = std::env::current_exe().map_err(words)?;
    let out = Process::new(exe.with_file_name(PROGRAM))
        .args(ask.args())
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
        .map_err(words)?;
    let said = String::from_utf8_lossy(&out.stdout);
    let mut why = String::from("it said nothing");
    for event in said.lines().filter_map(Event::parse) {
        match event {
            Event::Trimmed(exact, _) => return Ok(exact),
            Event::Error(e) => why = e,
            Event::Full(_) => why = "the drive is full".into(),
            _ => {}
        }
    }
    Err(why)
}

/// The settings were saved: they are read again.
pub fn settings_changed() {
    tell(Msg::Settings);
}

/// Starts the thread, and follows what is in front.
pub fn start(hooks: Hooks) {
    let (to, from) = mpsc::channel();
    let (end, through) = mpsc::channel();
    {
        let mut host = HOST.lock_safe();
        if host.is_some() {
            return;
        }
        *host = Some(Host {
            to: to.clone(),
            levels: [0.0; 2],
            status: Status::default(),
            taken: None,
            through,
        });
    }
    let started = std::thread::Builder::new()
        .name("recorder".into())
        .spawn(move || {
            run(&hooks, &to, &from);
            let _ = end.send(());
        });
    if let Err(e) = started {
        crate::log::error("recorder", &e);
        *HOST.lock_safe() = None;
        return;
    }
    static FOLLOWS: std::sync::Once = std::sync::Once::new();
    FOLLOWS.call_once(|| {
        hub::on_front(|f| {
            if !(f.ours && OVER.load(Ordering::Relaxed)) {
                tell(Msg::Front(f.clone()));
            }
        });
        hub::start_saved();
    });
    tell(Msg::Front(hub::front()));
}

/// Ends the recorder, once what it writes is whole (VANTA quits).
pub fn stop() {
    let host = HOST.lock_safe().take();
    if let Some(host) = host {
        let _ = host.to.send(Msg::Stop);
        let _ = host.through.recv_timeout(TO_END + Duration::from_secs(2));
    }
}

/// The recorder with these options, its window never seen.
fn program(options: &Options) -> std::io::Result<Process> {
    let mut program = Process::new(std::env::current_exe()?.with_file_name(PROGRAM));
    program
        .args(options.args())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0);
    Ok(program)
}

/// The recorder that runs, 0 for none ([`process`]).
static PROCESS: AtomicU32 = AtomicU32::new(0);

/// The process of the recorder that was started last, while it runs.
pub fn process() -> Option<u32> {
    Some(PROCESS.load(Ordering::Relaxed)).filter(|p| *p != 0)
}

/// A recorder that was started.
struct Runs {
    number: u32,
    child: Child,
    /// Until it is told to end.
    input: Option<ChildStdin>,
}

impl Runs {
    fn start(number: u32, options: &Options, to: &Sender<Msg>) -> std::io::Result<Self> {
        let mut child = program(options)?.spawn()?;
        let none = || std::io::Error::other("no pipe");
        let input = child.stdin.take().ok_or_else(none)?;
        let output = child.stdout.take().ok_or_else(none)?;
        let to = to.clone();
        std::thread::Builder::new()
            .name("recorder-says".into())
            .spawn(move || {
                for line in BufReader::new(output).lines().map_while(Result::ok) {
                    if let Some(event) = Event::parse(&line) {
                        if to.send(Msg::Said(number, event)).is_err() {
                            return;
                        }
                    }
                }
                let _ = to.send(Msg::Ended(number));
            })?;
        PROCESS.store(child.id(), Ordering::Relaxed);
        Ok(Self {
            number,
            child,
            input: Some(input),
        })
    }

    fn tell(&mut self, command: &Command) {
        // One that is gone says so itself, by its output's end.
        let Some(input) = &mut self.input else {
            return;
        };
        let _ = writeln!(input, "{}", command.line());
        let _ = input.flush();
    }

    /// Has it finish and go, and waits for that no longer than it may take.
    fn end(mut self) {
        self.finish();
        self.forgotten();
    }

    /// It runs no longer; another may already.
    fn forgotten(&self) {
        let id = self.child.id();
        let _ = PROCESS.compare_exchange(id, 0, Ordering::Relaxed, Ordering::Relaxed);
    }

    fn finish(&mut self) {
        self.tell(&Command::Quit);
        drop(self.input.take());
        let until = Instant::now() + TO_END;
        while Instant::now() < until {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        crate::log::error("recorder", &"it did not end: stopped");
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Has a recorder of its own finish what a crash cut off, if anything was.
fn mend(options: &Options, shown: &Arc<dyn Fn(Shown) + Send + Sync>) {
    let waits = options
        .open
        .as_deref()
        .is_some_and(|list| !film::noted(list).is_empty());
    if !waits {
        return;
    }
    aside(options.clone(), MEND, shown);
}

/// Has a recorder of its own do the one thing `word` says, and tells what
/// it says of it.
fn aside(
    options: Options,
    word: &'static str,
    shown: &Arc<dyn Fn(Shown) + Send + Sync>,
) -> Option<std::thread::JoinHandle<()>> {
    let shown = Arc::clone(shown);
    let does = move || match program(&options).and_then(|mut p| p.arg(word).output()) {
        Ok(out) => {
            let said = String::from_utf8_lossy(&out.stdout);
            for event in said.lines().filter_map(Event::parse) {
                if let Event::Error(e) = &event {
                    crate::log::error("recorder", e);
                }
                shown(Shown::Said(event));
            }
        }
        Err(e) => crate::log::error("recorder", &e),
    };
    let named = std::thread::Builder::new().name("recorder-aside".into());
    named
        .spawn(does)
        .inspect_err(|e| crate::log::error("recorder", e))
        .ok()
}

/// What the decider hears of `front`, with the screen the pointer is on now
/// and what the user chose, while that is there.
fn seen(hooks: &Hooks, front: &hub::Front) -> News {
    let connected = |name: &str| screens::named(name).is_ok_and(|s| s.name == name);
    let pin = (hooks.pin)().there(screens::is_there, connected);
    News::Front(Front {
        game: front.game,
        pid: front.pid,
        exe: front.exe.clone(),
        window: front.window,
        screen: screens::under_the_pointer(),
        pin,
    })
}

struct Worker<'a> {
    hooks: &'a Hooks,
    to: &'a Sender<Msg>,
    decides: Recorder,
    /// What the graphics card has, once somebody needs to know.
    has: Option<Vec<Able>>,
    front: hub::Front,
    runs: Option<Runs>,
    /// Those that were ended, still writing what they had.
    ending: Vec<std::thread::JoinHandle<()>>,
    was: Status,
}

/// What the settings ask for. The graphics card is asked before anything is
/// to run, and not for a replay that is off.
fn wish(hooks: &Hooks, has: &mut Option<Vec<Able>>, now: bool) -> Wish {
    let wish = (hooks.wish)(has.as_deref().unwrap_or_default());
    if has.is_some() || !(now || wish.replay) {
        return wish;
    }
    *has = crate::home::capture_video::ask();
    (hooks.wish)(has.as_deref().unwrap_or_default())
}

fn run(hooks: &Hooks, to: &Sender<Msg>, from: &Receiver<Msg>) {
    let mut has = None;
    let asked = wish(hooks, &mut has, false);
    mend(&asked.options, &hooks.shown);
    let mut worker = Worker {
        hooks,
        to,
        decides: Recorder::new(asked),
        has,
        front: hub::Front::default(),
        runs: None,
        ending: Vec::new(),
        was: Status::default(),
    };
    worker.hear(News::Time);
    loop {
        // Asleep until there is news, or until something is due.
        let now = Instant::now();
        let msg = match worker.decides.due(now) {
            Some(due) => from.recv_timeout(due.saturating_duration_since(now)),
            None => from.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match msg {
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => worker.hear(News::Time),
            Ok(msg) => worker.take(msg),
        }
        worker.pass_on();
    }
    if let Some(r) = worker.runs.take() {
        r.end();
    }
    for t in worker.ending {
        let _ = t.join();
    }
    // A recording that ended with VANTA is on the list of what was saved.
    while let Ok(msg) = from.try_recv() {
        if let Msg::Said(_, event) = msg {
            if is_file(&event) {
                (hooks.shown)(Shown::Said(event));
            }
        }
    }
}

/// It tells of a file, whoever says it.
fn is_file(event: &Event) -> bool {
    matches!(
        event,
        Event::Saved(_)
            | Event::Wrong(..)
            | Event::RecordingPart(_)
            | Event::RecordingSaved(_)
            | Event::Screenshot(_)
            | Event::Mended(_)
    )
}

impl Worker<'_> {
    fn take(&mut self, msg: Msg) {
        match msg {
            Msg::Ask(ask) => {
                // The pointer may be on another screen by now.
                self.hear(seen(self.hooks, &self.front));
                if self.has.is_none() && ask == Ask::Record {
                    let wish = wish(self.hooks, &mut self.has, true);
                    self.hear(News::Wish(Box::new(wish)));
                }
                self.hear(News::Asked(ask));
            }
            Msg::Settings => {
                let wish = wish(self.hooks, &mut self.has, false);
                self.hear(News::Wish(Box::new(wish)));
                self.hear(seen(self.hooks, &self.front));
            }
            // With VANTA itself in front, what was there before still is.
            Msg::Front(front) if front.ours => {}
            Msg::Front(front) => {
                self.hear(seen(self.hooks, &front));
                self.front = front;
            }
            Msg::Gone(pid) => {
                if self.front.pid == pid {
                    self.front = hub::Front::default();
                }
                self.hear(News::Gone(pid));
            }
            Msg::Said(number, event) => {
                if self.runs.as_ref().is_some_and(|r| r.number == number) {
                    self.hear(News::Said(event));
                } else if is_file(&event) {
                    (self.hooks.shown)(Shown::Said(event));
                }
            }
            Msg::Ended(number) => {
                if let Some(mut r) = self.runs.take_if(|r| r.number == number) {
                    // Its files are let go once it is gone altogether.
                    let _ = r.child.wait();
                    r.forgotten();
                    // The graphics card may be another now.
                    self.has = None;
                }
                self.hear(News::Ended(number));
            }
            Msg::Stop => {}
        }
    }

    fn hear(&mut self, news: News) {
        for d in self.decides.hear(news, Instant::now()) {
            match d {
                Do::Start(number, options) => match Runs::start(number, &options, self.to) {
                    Ok(r) => self.runs = Some(r),
                    Err(e) => {
                        crate::log::error("recorder", &e);
                        let _ = self.to.send(Msg::Ended(number));
                    }
                },
                Do::Tell(command) => {
                    if let Some(r) = &mut self.runs {
                        r.tell(&command);
                    }
                }
                Do::Stop => {
                    if let Some(r) = self.runs.take() {
                        self.ending.retain(|t| !t.is_finished());
                        self.ending.push(std::thread::spawn(move || r.end()));
                    }
                }
                Do::Watch(pid) => {
                    let to = self.to.clone();
                    let watch = move || {
                        if hub::wait_for_the_end_of(pid) {
                            let _ = to.send(Msg::Gone(pid));
                        }
                    };
                    let named = std::thread::Builder::new().name("recorder-waits".into());
                    if let Err(e) = named.spawn(watch) {
                        crate::log::error("recorder", &e);
                    }
                }
                Do::Shoot(options) => {
                    self.ending.retain(|t| !t.is_finished());
                    self.ending.extend(aside(*options, SHOT, &self.hooks.shown));
                }
                Do::Levels(levels) => {
                    if let Some(host) = HOST.lock_safe().as_mut() {
                        for (most, now) in host.levels.iter_mut().zip(levels) {
                            *most = most.max(now);
                        }
                    }
                }
                Do::Mend => mend(&(self.hooks.wish)(&[]).options, &self.hooks.shown),
                Do::Show(what) => {
                    if let Shown::Said(Event::Error(e)) = &what {
                        crate::log::error("recorder", e);
                    }
                    (self.hooks.shown)(what);
                }
            }
        }
    }

    /// Tells the app when the status is another.
    fn pass_on(&mut self) {
        let state = self.decides.state();
        let (since, paused) = self.was.times(state, Instant::now());
        let now = Status {
            state,
            made: self.decides.running().copied(),
            since,
            paused,
            counts: self.decides.counts(),
            muted: Voice::ALL.map(|v| self.decides.muted(v)),
            waits: self.decides.waits(),
        };
        if now == self.was {
            return;
        }
        self.was = now;
        if let Some(host) = HOST.lock_safe().as_mut() {
            host.status = now;
            host.taken = self.decides.taken();
        }
        (self.hooks.changed)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_is_no_part_of_a_recording() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut status = Status::default();
        // As it is told, second by second: ten recorded, five paused, and
        // three more.
        let mut told = |state: State, s: u64| {
            let (since, paused) = status.times(state, at(s));
            status = Status {
                state,
                since,
                paused,
                ..Status::default()
            };
            status
        };
        assert_eq!(told(State::Keeping, 0).recorded(), None);
        told(State::Recording, 1);
        let held = told(State::Held, 11);
        assert_eq!(held.recorded(), Some(Duration::from_secs(10)));
        // Still paused, it stands still.
        let held = told(State::Held, 14);
        assert_eq!(held.recorded(), Some(Duration::from_secs(10)));
        let on = told(State::Recording, 16);
        assert_eq!(on.paused, None);
        assert_eq!(at(19) - on.since.unwrap(), Duration::from_secs(13));
        // It ended: the next one begins from nothing.
        assert_eq!(told(State::Keeping, 19).recorded(), None);
        assert_eq!(told(State::Recording, 30).since, Some(at(30)));
    }
}
