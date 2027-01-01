//! When the recorder runs and what it is told (`05` C5).
//!
//! `vanta-capture.exe` runs while the instant replay has something to keep,
//! or for one recording or screenshot. This is the part that decides: it
//! hears of shortcuts, settings, what is in front and what the recorder
//! says, and answers with what is to be done ([`Do`]). It starts nothing
//! itself and asks for the time, so its tests need neither a recorder nor
//! to wait; [`crate::recorder_host`] does what it says.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use vanta_capture::protocol::{Command, Event, Options, Running};
use vanta_capture::sound::Voice;
use vanta_capture::source::Source;

/// What the user asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// The last so many seconds; `None`: all that is kept.
    Save(Option<u32>),
    /// Start a recording, or end the one that runs; count down first, or
    /// give that up.
    Record,
    /// Pause the recording that runs, or have it go on.
    Hold,
    /// Mark this moment of it.
    Mark,
    /// Of what a recording would be of now.
    Screenshot,
    /// Of the window in front, and nothing else of the screen.
    ShotOfWindow,
    ShotOf(Source),
    /// Take one of the two sounds out of the videos, or back in.
    Mute(Voice),
    /// Say how loud each is, or no longer ([`Do::Levels`]).
    Meters(bool),
}

/// When the replay runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum When {
    #[default]
    Games,
    Apps,
    Always,
}

/// The program in front.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Front {
    pub game: bool,
    /// 0: none that can be told.
    pub pid: u32,
    /// Its file's name, lower case.
    pub exe: String,
    pub window: isize,
    /// The screen the pointer is on.
    pub screen: String,
    /// What the user chose to capture, while it is there.
    pub pin: Option<Source>,
}

/// What the settings ask for.
#[derive(Debug, Clone, PartialEq)]
pub struct Wish {
    pub replay: bool,
    pub when: When,
    /// The apps the replay is for with [`When::Apps`], as [`Front::exe`].
    pub apps: Vec<String>,
    /// The apps a recording begins with by itself, as [`Front::exe`]
    /// (`05` C6).
    pub records: Vec<String>,
    /// So many seconds are counted down before a recording that was asked
    /// for.
    pub countdown: u32,
    pub options: Options,
}

/// What the decider hears.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Asked(Ask),
    /// The settings changed.
    Wish(Box<Wish>),
    Front(Front),
    /// The program with this process id ended.
    Gone(u32),
    /// The recorder says something.
    Said(Event),
    /// The recorder that was started as number `.0` ended.
    Ended(u32),
    /// Nothing: the time asked for came ([`Recorder::due`]).
    Time,
}

/// What is to be done, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// Start the recorder as number `.0`.
    Start(u32, Box<Options>),
    Tell(Command),
    /// Take a screenshot of this source beside whatever runs.
    Shoot(Box<Options>),
    /// End it; it finishes what it is writing.
    Stop,
    /// Say when this program ends.
    Watch(u32),
    /// Make the recording whole that the recorder left when it crashed.
    Mend,
    /// How loud the PC's sound and the microphone are just now.
    Levels([f32; 2]),
    /// For the user.
    Show(Shown),
}

/// What the user is told.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    /// The recorder's own words: a clip was saved, a recording began.
    Said(Event),
    /// A save was asked for and the replay is off.
    ReplayOff,
    /// A save was asked for and nothing it is for was in front yet.
    NothingYet,
    /// The recorder ended as often as it was started, and is not started
    /// again until something is asked for or changed.
    NoStart,
    /// One of the two sounds is out of the videos now, or in them.
    Muted(Voice, bool),
    /// There is no recording to pause or to mark.
    NotRecording,
}

/// What the page, the panel and the tray show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Off,
    /// The replay is on and waits for a game.
    Waiting,
    /// The recorder starts.
    Starting,
    /// The game is not in front: the replay keeps what it has.
    Paused,
    Keeping,
    Recording,
    /// The recording is paused.
    Held,
    /// The recorder does not start ([`Shown::NoStart`]).
    Failed,
}

/// The program is not in front for this long before the replay pauses: a
/// glance at another window does not stop it.
const PAUSE_AFTER: Duration = Duration::from_secs(2);
/// A recording whose window closed ends after this long: a game may only
/// be opening another one, for the full screen.
const GONE_AFTER: Duration = Duration::from_secs(3);
/// Not back for this long, the replay is let go, and its memory with it.
const LET_GO_AFTER: Duration = Duration::from_secs(600);
/// After the program ended there is this long to save its last moments.
const ENDED_AFTER: Duration = Duration::from_secs(60);
/// A recorder that ends sooner than this did not run well.
const QUICK: Duration = Duration::from_secs(60);
/// So many times in a row, and it is not started again until something is
/// asked for or changed.
const TRIES: u32 = 3;
const AGAIN_AFTER: Duration = Duration::from_secs(5);

/// The program the replay runs for.
#[derive(Debug, Clone, PartialEq)]
struct Session {
    pid: u32,
    /// Since when it is not in front.
    left: Option<Instant>,
    /// When it ended.
    ended: Option<Instant>,
}

impl Session {
    fn pauses(&self) -> Option<Instant> {
        self.left.map(|t| t + PAUSE_AFTER)
    }

    fn over(&self) -> Option<Instant> {
        let left = self.left.map(|t| t + LET_GO_AFTER);
        let ended = self.ended.map(|t| t + ENDED_AFTER);
        left.into_iter().chain(ended).min()
    }
}

/// The recorder that runs.
#[derive(Debug)]
struct Run {
    number: u32,
    options: Options,
    since: Instant,
    /// What it made of the options, once it captures.
    ready: Option<Running>,
    source: Source,
    /// The program whose window that is; 0: it is a screen.
    pid: u32,
    /// Since when that window is closed.
    gone: Option<Instant>,
    paused: bool,
    /// It was told to record, and has not said that this is over.
    records: bool,
    /// The recording, once it began: its first file.
    recording: Option<PathBuf>,
    /// It is paused.
    held: bool,
    /// It was told to end by itself.
    ends: bool,
    /// Clips and screenshots asked for and not answered yet.
    owed: u32,
    /// The clip asked for last is of all that is kept.
    whole: bool,
    /// It was just saved: with another recorder nothing would be lost.
    saved: bool,
}

/// Whether a recorder with the options `a` keeps the same moments as one
/// with `b`. Where files go and how they are is no part of them, and
/// neither is what a recording has drawn over it.
fn keep_alike(a: &Options, b: &Options) -> bool {
    let files = Options {
        over: b.over.clone(),
        folder: b.folder.clone(),
        names: b.names,
        form: b.form,
        split: b.split,
        shots: b.shots,
        open: b.open.clone(),
        ..a.clone()
    };
    files == *b
}

/// Whether both save clips under the same names in the same place.
fn save_alike(a: &Options, b: &Options) -> bool {
    a.folder == b.folder && a.names == b.names && a.form == b.form
}

/// Whether both take the same screenshots.
fn shoot_alike(a: &Options, b: &Options) -> bool {
    a.folder == b.folder && a.names == b.names && a.shots == b.shots && a.cursor == b.cursor
}

impl Run {
    /// It captures this now.
    fn shows(&self, source: &Source) -> bool {
        let runs = self.ready.is_some() && !self.paused && self.gone.is_none();
        runs && self.source == *source
    }

    fn answered(&mut self) {
        self.owed = self.owed.saturating_sub(1);
    }

    /// The recording is over, or did not begin.
    fn recorded(&mut self) {
        self.recording = None;
        self.records = false;
        self.held = false;
        self.ends = false;
    }
}

#[derive(Debug)]
pub struct Recorder {
    wish: Wish,
    front: Front,
    session: Option<Session>,
    run: Option<Run>,
    number: u32,
    /// What waits for the recorder to be ready.
    asked: Vec<Ask>,
    /// When the recording that was asked for begins.
    counts: Option<Instant>,
    /// The program a recording began with by itself, while that runs, and
    /// all it was begun for: one that the user ended does not begin again.
    auto: Option<u32>,
    begun: HashSet<u32>,
    /// The programs whose end is told ([`Do::Watch`]).
    watched: HashSet<u32>,
    /// What was chosen and is there no longer.
    lost: Option<Source>,
    /// The meters are shown.
    meters: bool,
    muted: [bool; 2],
    fails: u32,
    again: Option<Instant>,
}

impl Recorder {
    pub fn new(wish: Wish) -> Self {
        Self {
            wish,
            front: Front::default(),
            session: None,
            run: None,
            number: 0,
            asked: Vec::new(),
            counts: None,
            auto: None,
            begun: HashSet::new(),
            watched: HashSet::new(),
            lost: None,
            meters: false,
            muted: [false; 2],
            fails: 0,
            again: None,
        }
    }

    pub fn state(&self) -> State {
        match &self.run {
            Some(r) if r.recording.is_some() && r.held => State::Held,
            Some(r) if r.recording.is_some() => State::Recording,
            None if self.fails >= TRIES => State::Failed,
            _ if !self.wish.replay => State::Off,
            _ if !self.keeps() => State::Waiting,
            Some(r) if r.paused => State::Paused,
            Some(r) if r.ready.is_some() => State::Keeping,
            _ => State::Starting,
        }
    }

    /// What the recorder made of what was asked of it, once it captures.
    pub fn running(&self) -> Option<&Running> {
        self.run.as_ref()?.ready.as_ref()
    }

    /// What is recorded, or will be once the count is over.
    pub fn taken(&self) -> Option<Source> {
        let records = self.run.as_ref().filter(|r| r.recording.is_some());
        let counted = || self.counts.map(|_| self.source().0);
        records.map(|r| r.source.clone()).or_else(counted)
    }

    /// When the recording begins that is counted down to.
    pub fn counts(&self) -> Option<Instant> {
        self.counts
    }

    pub fn muted(&self, voice: Voice) -> bool {
        self.muted[voice as usize]
    }

    /// The settings of files changed, and clips are saved as before: what is
    /// kept would be lost with the recorder that has it.
    pub fn waits(&self) -> bool {
        let run = self.run.as_ref().filter(|r| r.ready.is_some());
        self.keeps() && run.is_some_and(|r| !save_alike(&r.options, &self.wish.options))
    }

    /// A recording runs, or was asked for.
    fn records(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.records) || self.asked.contains(&Ask::Record)
    }

    /// A recording begins with what is in front.
    fn chosen(&self) -> bool {
        self.wish.records.contains(&self.front.exe)
    }

    /// The replay is for what is in front.
    fn wanted(&self) -> bool {
        match self.wish.when {
            When::Games => self.front.game,
            When::Apps => self.wish.apps.contains(&self.front.exe),
            When::Always => true,
        }
    }

    /// What the user chose, while it is there.
    fn pinned(&self) -> Option<&Source> {
        let pin = self.front.pin.as_ref();
        pin.filter(|p| self.lost.as_ref() != Some(p))
    }

    /// What is captured with this in front, and the program it is of: what
    /// was chosen, else the window of a game or of an app the replay or a
    /// recording is for, else the screen.
    fn source(&self) -> (Source, u32) {
        if let Some(chosen) = self.pinned() {
            return (chosen.clone(), 0);
        }
        let app = self.wish.when == When::Apps && self.wanted() || self.chosen();
        if (self.front.game || app) && self.front.window != 0 {
            let handle = self.front.window;
            let inside = true;
            return (Source::Window { handle, inside }, self.front.pid);
        }
        (Source::Screen(self.front.screen.clone()), 0)
    }

    /// The replay has something to keep now.
    fn keeps(&self) -> bool {
        self.wish.replay && (self.wish.when == When::Always || self.session.is_some())
    }

    /// Hears `news` at `now`, and says what is to be done.
    pub fn hear(&mut self, news: News, now: Instant) -> Vec<Do> {
        let mut out = Vec::new();
        let mut again = false;
        match news {
            News::Time => {}
            News::Asked(ask) => self.asked_for(ask, now, &mut out),
            News::Wish(wish) => {
                self.wish = *wish;
                self.fails = 0;
                self.again = None;
            }
            News::Front(front) => {
                // A window that closed stays closed; a screen may be back.
                let other = self.front != front;
                self.lost
                    .take_if(|lost| other && !matches!(lost, Source::Window { .. }));
                self.front = front;
                // It may be a window that could not be captured before.
                again = true;
            }
            News::Gone(pid) => {
                self.watched.remove(&pid);
                self.begun.remove(&pid);
                // What began with it ends with it.
                let run = self.run.as_mut().filter(|r| r.recording.is_some());
                if self.auto.take_if(|p| *p == pid).is_some() {
                    if let Some(run) = run.filter(|r| !r.ends) {
                        run.ends = true;
                        out.push(Do::Tell(Command::Record));
                    }
                }
                if let Some(s) = self.session.as_mut().filter(|s| s.pid == pid) {
                    s.left.get_or_insert(now);
                    s.ended = Some(now);
                }
                // Until Windows says what is in front now, it is not that.
                if self.front.pid == pid {
                    self.front = Front {
                        screen: std::mem::take(&mut self.front.screen),
                        pin: self.front.pin.take(),
                        ..Front::default()
                    };
                }
            }
            News::Said(event) => self.said(event, now, &mut out),
            News::Ended(number) => self.ended(number, now, &mut out),
        }
        if self.counts.take_if(|t| now >= *t).is_some() {
            self.asked.push(Ask::Record);
        }
        self.follow_the_front(now, &mut out);
        self.follow_the_chosen(&mut out);
        self.settle(again, now, &mut out);
        out
    }

    fn asked_for(&mut self, ask: Ask, now: Instant, out: &mut Vec<Do>) {
        match ask {
            Ask::Hold | Ask::Mark => {
                let run = self.run.as_mut().filter(|r| r.recording.is_some());
                let Some(run) = run else {
                    out.push(Do::Show(Shown::NotRecording));
                    return;
                };
                out.push(Do::Tell(if ask == Ask::Mark {
                    Command::Mark
                } else {
                    run.held = !run.held;
                    Command::Hold(run.held)
                }));
            }
            Ask::Record if self.wish.countdown > 0 && !self.records() => {
                self.fails = 0;
                self.again = None;
                let long = Duration::from_secs(self.wish.countdown.into());
                // A second time gives it up.
                self.counts = self.counts.is_none().then(|| now + long);
            }
            Ask::Save(_) if !self.keeps() => {
                let why = if self.wish.replay {
                    Shown::NothingYet
                } else {
                    Shown::ReplayOff
                };
                out.push(Do::Show(why));
            }
            Ask::Mute(voice) => {
                let muted = &mut self.muted[voice as usize];
                *muted = !*muted;
                out.push(Do::Show(Shown::Muted(voice, *muted)));
                if self.run.as_ref().is_some_and(|r| r.ready.is_some()) {
                    out.push(Do::Tell(self.gain(voice)));
                }
            }
            Ask::Meters(on) => {
                self.meters = on;
                if self.run.as_ref().is_some_and(|r| r.ready.is_some()) {
                    out.push(Do::Tell(Command::Meters(on)));
                }
            }
            Ask::Screenshot => {
                let (source, _) = self.source();
                // What is captured already has its picture ready.
                match &mut self.run {
                    Some(run)
                        if run.shows(&source) && shoot_alike(&run.options, &self.wish.options) =>
                    {
                        run.owed += 1;
                        out.push(Do::Tell(Command::Screenshot));
                    }
                    _ => out.push(self.shoot(source)),
                }
            }
            Ask::ShotOfWindow => {
                let source = match self.front.window {
                    0 => Source::Screen(self.front.screen.clone()),
                    handle => Source::Window {
                        handle,
                        inside: false,
                    },
                };
                out.push(self.shoot(source));
            }
            Ask::ShotOf(source) => out.push(self.shoot(source)),
            _ => {
                // Whoever asks gets another try.
                self.fails = 0;
                self.again = None;
                self.asked.push(ask);
            }
        }
    }

    fn shoot(&self, source: Source) -> Do {
        let mut options = self.wish.options.clone();
        options.source = source;
        Do::Shoot(Box::new(options))
    }

    fn gain(&self, voice: Voice) -> Command {
        let gain = self.wish.options.gains[voice as usize];
        Command::Gain(voice, if self.muted(voice) { 0.0 } else { gain })
    }

    fn said(&mut self, event: Event, now: Instant, out: &mut Vec<Do>) {
        let Some(run) = &mut self.run else {
            return;
        };
        match &event {
            Event::Ready(made) => {
                run.ready = Some(*made);
                for voice in Voice::ALL {
                    if self.muted(voice) {
                        out.push(Do::Tell(self.gain(voice)));
                    }
                }
                if self.meters {
                    out.push(Do::Tell(Command::Meters(true)));
                }
                return;
            }
            Event::RecordingStarted(path) => {
                run.recording = Some(path.clone());
            }
            Event::RecordingSaved(_) => run.recorded(),
            Event::Held(held) => run.held = *held,
            Event::Marked(_) | Event::RecordingPart(_) => {}
            Event::Saved(_) => {
                run.answered();
                run.saved = run.whole;
            }
            Event::Screenshot(_) => run.answered(),
            // A recording that ends for its drive is still saved, and that
            // comes next. Anything else that finds it full is not done.
            Event::Full(path) if run.recording.as_ref() == Some(path) => {}
            Event::Slow(_) => {}
            Event::Full(_) if run.records && run.recording.is_none() => run.records = false,
            Event::Full(_) => run.answered(),
            // What it could not do it answers no more.
            Event::Error(e) => match e.split(':').next().unwrap_or_default() {
                "recording" => run.recorded(),
                "save" | "screenshot" => run.answered(),
                _ => {}
            },
            Event::SourceGone(source) => {
                // One it had before is no news.
                if *source == run.source {
                    run.gone = Some(now);
                }
                if self.front.pin.as_ref() == Some(source) {
                    self.lost = Some(source.clone());
                }
                return;
            }
            Event::Levels(levels) => {
                out.push(Do::Levels(*levels));
                return;
            }
            Event::Encoders(_) | Event::Webcam(..) | Event::Inside(_) => return,
            Event::Trimmed(..) | Event::Tested(_) => return,
            Event::Mended(_) | Event::Missing(..) | Event::NotOver(_) | Event::Wrong(..) => {}
        }
        if !run.records {
            self.auto = None;
        }
        out.push(Do::Show(Shown::Said(event)));
    }

    fn ended(&mut self, number: u32, now: Instant, out: &mut Vec<Do>) {
        let Some(run) = self.run.take_if(|r| r.number == number) else {
            return;
        };
        if run.recording.is_some() {
            out.push(Do::Mend);
        }
        if now - run.since < QUICK {
            self.fails += 1;
            self.again = Some(now + AGAIN_AFTER * self.fails);
        } else {
            self.fails = 0;
        }
        self.auto = None;
        if self.fails == TRIES {
            self.asked.clear();
            self.counts = None;
            out.push(Do::Show(Shown::NoStart));
        }
    }

    /// The program the replay runs for: the last one wanted that was in
    /// front, for a while.
    fn follow_the_front(&mut self, now: Instant, out: &mut Vec<Do>) {
        if !self.wish.replay || self.wish.when == When::Always {
            self.session = None;
            return;
        }
        if self.wanted() {
            let pid = self.front.pid;
            if self.session.as_ref().is_none_or(|s| s.pid != pid) {
                self.fails = 0;
                self.again = None;
            }
            self.session = Some(Session {
                pid,
                left: None,
                ended: None,
            });
            if self.watched.insert(pid) {
                out.push(Do::Watch(pid));
            }
        } else if let Some(s) = &mut self.session {
            s.left.get_or_insert(now);
        }
        self.session
            .take_if(|s| s.over().is_some_and(|over| now >= over));
    }

    /// A recording begins with the program it was chosen for, and ends with
    /// it ([`News::Gone`]), or 3 s after its window closed.
    fn follow_the_chosen(&mut self, out: &mut Vec<Do>) {
        let pid = self.front.pid;
        if !self.chosen() || pid == 0 || !self.begun.insert(pid) {
            return;
        }
        if self.watched.insert(pid) {
            out.push(Do::Watch(pid));
        }
        // One that runs, or is about to, goes on as it is.
        if !self.records() && self.counts.is_none() {
            self.fails = 0;
            self.again = None;
            self.auto = Some(pid);
            self.asked.push(Ask::Record);
        }
    }

    /// How loud each sound is needs no other recorder.
    fn follow_the_gains(&mut self, out: &mut Vec<Do>) {
        let gains = self.wish.options.gains;
        let Some(run) = self.run.as_mut().filter(|r| r.ready.is_some()) else {
            return;
        };
        let was = std::mem::replace(&mut run.options.gains, gains);
        for voice in Voice::ALL {
            let i = voice as usize;
            if was[i] != gains[i] && !self.muted(voice) {
                out.push(Do::Tell(self.gain(voice)));
            }
        }
    }

    /// Starts, ends and tells the recorder what it takes to be as wished.
    /// `again`: a source it could not have may be tried once more.
    fn settle(&mut self, again: bool, now: Instant, out: &mut Vec<Do>) {
        let keeps = self.keeps();
        let (source, pid) = self.source();
        // Ready before the count is over.
        let asked = !self.asked.is_empty() || self.counts.is_some();
        self.follow_the_gains(out);
        // A recording is made as the settings are now.
        let anew = self.counts.is_some() || self.asked.contains(&Ask::Record);
        let away = self.session.as_ref().is_some_and(|s| s.left.is_some());
        if let Some(run) = &mut self.run {
            let busy = run.records || run.owed > 0;
            let needed = keeps || asked || busy;
            // Other settings: once nothing is being written. What is kept is
            // lost with the recorder: not for a file's name.
            let saved = std::mem::take(&mut run.saved) && !away;
            let loses = keeps && run.ready.is_some() && !anew && !saved;
            let same = if loses {
                keep_alike(&run.options, &self.wish.options)
            } else {
                run.options == self.wish.options
            };
            let changed = !same && !busy;
            if !needed || changed {
                self.run = None;
                out.push(Do::Stop);
            }
        }
        let needed = keeps || asked;
        let Some(run) = &mut self.run else {
            let wait = self.fails >= TRIES || self.again.is_some_and(|t| now < t);
            if needed && !wait {
                self.number += 1;
                let mut options = self.wish.options.clone();
                options.source = source.clone();
                out.push(Do::Start(self.number, Box::new(options)));
                self.run = Some(Run {
                    number: self.number,
                    options: self.wish.options.clone(),
                    since: now,
                    ready: None,
                    source,
                    pid,
                    gone: None,
                    paused: false,
                    records: false,
                    recording: None,
                    held: false,
                    ends: false,
                    owed: 0,
                    whole: false,
                    saved: false,
                });
            }
            return;
        };
        if run.ready.is_none() {
            return;
        }
        let session = self.session.as_ref();
        // What is in front is what is captured, but a recording stays with
        // what it began with (another window of the same game, once the
        // first is closed), and so does the replay with a game that is left.
        let away = session.is_some_and(|s| s.left.is_some());
        let begins = !run.records && self.asked.contains(&Ask::Record);
        // What is in front is what a recording is of, and no part of a replay
        // that is not for it.
        let left = session.and_then(Session::pauses).is_some_and(|t| now >= t);
        let paused = !run.records && session.is_some() && left;
        if paused && !run.paused && !begins {
            run.paused = true;
            out.push(Do::Tell(Command::Pause));
        }
        let moves = if run.records {
            run.gone.is_some() && run.pid != 0 && run.pid == pid
        } else {
            begins || !away
        };
        let other = run.source != source || again && run.gone.is_some();
        if moves && other {
            run.source = source.clone();
            run.pid = pid;
            run.gone = None;
            out.push(Do::Tell(Command::Source(source)));
        }
        if let Some(gone) = run.gone {
            if run.records {
                // The game is over, and its recording.
                if run.recording.is_some() && !run.ends && now >= gone + GONE_AFTER {
                    run.gone = None;
                    run.ends = true;
                    out.push(Do::Tell(Command::Record));
                }
            } else if session.is_none() {
                // The screen, until something else is in front.
                run.source = Source::Screen(self.front.screen.clone());
                run.pid = 0;
                run.gone = None;
                out.push(Do::Tell(Command::Source(run.source.clone())));
            }
        }
        for ask in self.asked.drain(..) {
            let command = match ask {
                Ask::Save(secs) => {
                    run.owed += 1;
                    let kept = run.ready.map_or(0, |made| made.seconds);
                    run.whole = secs.is_none_or(|secs| secs >= kept);
                    Command::Save(secs)
                }
                Ask::Record => {
                    run.records = true;
                    // It comes out of a pause by itself.
                    run.paused = false;
                    Command::Record
                }
                // Done as soon as they are asked for.
                _ => continue,
            };
            out.push(Do::Tell(command));
        }
        // What was taken beside the program is no part of its replay.
        let follows = self.front.pin.is_none();
        let beside = away && follows && session.is_some_and(|s| s.pid != run.pid);
        let stops = left || beside || run.gone.is_some();
        let paused = !run.records && session.is_some() && stops;
        if paused != run.paused {
            run.paused = paused;
            out.push(Do::Tell(if paused {
                Command::Pause
            } else {
                Command::Resume
            }));
        }
    }

    /// When it wants to hear [`News::Time`], if nothing else comes first.
    pub fn due(&self, now: Instant) -> Option<Instant> {
        let session = self.session.as_ref();
        let again = self
            .again
            .filter(|_| self.run.is_none() && self.fails < TRIES);
        let pauses = session
            .and_then(Session::pauses)
            .filter(|_| self.run.as_ref().is_some_and(|r| !r.paused));
        let over = session.and_then(Session::over);
        let recorded = self.run.as_ref().filter(|r| r.recording.is_some());
        let gone = recorded.and_then(|r| r.gone).map(|t| t + GONE_AFTER);
        [again, pauses, over, gone, self.counts]
            .into_iter()
            .flatten()
            .filter(|t| *t > now)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_capture::codec::Codec;

    /// The decider with a clock of its own, and a recorder that answers.
    struct Lab {
        r: Recorder,
        now: Instant,
        number: u32,
    }

    fn wish(replay: bool, when: When) -> Wish {
        Wish {
            replay,
            when,
            apps: vec!["paint.exe".into()],
            records: Vec::new(),
            countdown: 0,
            options: Options::default(),
        }
    }

    fn game(pid: u32) -> Front {
        Front {
            game: true,
            pid,
            exe: format!("game{pid}.exe"),
            window: pid as isize * 10,
            screen: ONE.into(),
            pin: None,
        }
    }

    const ONE: &str = "DISPLAY1";

    fn desk() -> Front {
        Front {
            game: false,
            pid: 2,
            exe: "explorer.exe".into(),
            window: 5,
            screen: ONE.into(),
            pin: None,
        }
    }

    fn window(handle: isize) -> Source {
        let inside = true;
        Source::Window { handle, inside }
    }

    fn screen() -> Source {
        Source::Screen(ONE.into())
    }

    fn turned(source: Source) -> Do {
        Do::Tell(Command::Source(source))
    }

    fn gone(handle: isize) -> News {
        News::Said(Event::SourceGone(window(handle)))
    }

    fn made() -> Running {
        Running {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate: 20_000_000,
            codec: Codec::H264,
            hdr: false,
            software: false,
            tracks: 3,
            memory: true,
            seconds: 60,
        }
    }

    impl Lab {
        fn new(wish: Wish) -> Self {
            let mut lab = Self {
                r: Recorder::new(wish),
                now: Instant::now(),
                number: 0,
            };
            lab.hear(News::Time);
            lab
        }

        fn hear(&mut self, news: News) -> Vec<Do> {
            let out = self.r.hear(news, self.now);
            for d in &out {
                if let Do::Start(n, _) = d {
                    self.number = *n;
                }
            }
            out
        }

        /// The recorder captures.
        fn ready(&mut self) -> Vec<Do> {
            self.hear(News::Said(Event::Ready(made())))
        }

        /// Time goes by; what is due comes when it asked to be told.
        fn wait(&mut self, secs: u64) -> Vec<Do> {
            let end = self.now + Duration::from_secs(secs);
            let mut out = Vec::new();
            while let Some(due) = self.r.due(self.now).filter(|t| *t <= end) {
                self.now = due;
                out.extend(self.hear(News::Time));
            }
            self.now = end;
            out
        }
    }

    fn starts(out: &[Do]) -> bool {
        out.iter().any(|d| matches!(d, Do::Start(..)))
    }

    #[test]
    fn a_recording_is_counted_down_to_and_a_second_press_gives_it_up() {
        let counted = Wish {
            countdown: 3,
            ..wish(false, When::Games)
        };
        let mut lab = Lab::new(counted);
        // The recorder is there before it is needed.
        assert!(starts(&lab.hear(News::Asked(Ask::Record))));
        assert_eq!(lab.r.counts(), Some(lab.now + Duration::from_secs(3)));
        assert_eq!(lab.ready(), []);
        assert_eq!(lab.wait(2), []);
        assert_eq!(lab.wait(1), [Do::Tell(Command::Record)]);
        assert_eq!(lab.r.counts(), None);
        let began = Event::RecordingStarted("a.mp4".into());
        lab.hear(News::Said(began));
        // It ends at once.
        let end = lab.hear(News::Asked(Ask::Record));
        assert_eq!(end, [Do::Tell(Command::Record)]);
        let saved = Event::RecordingSaved("a.mp4".into());
        assert!(lab.hear(News::Said(saved)).contains(&Do::Stop));

        lab.hear(News::Asked(Ask::Record));
        lab.wait(1);
        assert_eq!(lab.hear(News::Asked(Ask::Record)), [Do::Stop]);
        assert_eq!(lab.r.counts(), None);
        assert_eq!(lab.wait(60), []);
    }

    #[test]
    fn a_recording_is_held_and_marked_while_there_is_one() {
        let mut lab = Lab::new(wish(false, When::Games));
        for ask in [Ask::Hold, Ask::Mark] {
            let out = lab.hear(News::Asked(ask));
            assert_eq!(out, [Do::Show(Shown::NotRecording)]);
        }
        lab.hear(News::Asked(Ask::Record));
        lab.ready();
        lab.hear(News::Said(Event::RecordingStarted("a.mp4".into())));
        let held = lab.hear(News::Asked(Ask::Hold));
        assert_eq!(held, [Do::Tell(Command::Hold(true))]);
        lab.hear(News::Said(Event::Held(true)));
        assert_eq!(lab.r.state(), State::Held);
        let mark = lab.hear(News::Asked(Ask::Mark));
        assert_eq!(mark, [Do::Tell(Command::Mark)]);
        let on = lab.hear(News::Asked(Ask::Hold));
        assert_eq!(on, [Do::Tell(Command::Hold(false))]);
        assert_eq!(lab.r.state(), State::Recording);
        // Ended while it is held, the next one runs.
        lab.hear(News::Asked(Ask::Hold));
        lab.hear(News::Asked(Ask::Record));
        lab.hear(News::Said(Event::RecordingSaved("a.mp4".into())));
        lab.hear(News::Asked(Ask::Record));
        lab.ready();
        lab.hear(News::Said(Event::RecordingStarted("b.mp4".into())));
        assert_eq!(lab.r.state(), State::Recording);
    }

    /// Its first file is what a recording is known by, however many it has.
    #[test]
    fn a_recording_in_many_files_is_one() {
        let mut lab = Lab::new(wish(false, When::Games));
        lab.hear(News::Asked(Ask::Record));
        lab.ready();
        lab.hear(News::Said(Event::RecordingStarted("a.mp4".into())));
        let part = Event::RecordingPart("a.mp4".into());
        let out = lab.hear(News::Said(part.clone()));
        assert_eq!(out, [Do::Show(Shown::Said(part))]);
        assert_eq!(lab.r.state(), State::Recording);
        lab.hear(News::Said(Event::Full("a.mp4".into())));
        assert_eq!(lab.r.state(), State::Recording);
        let out = lab.hear(News::Said(Event::RecordingSaved("b.mp4".into())));
        assert!(out.contains(&Do::Stop));
    }

    #[test]
    fn a_chosen_app_is_recorded_from_its_start_to_its_end() {
        let chosen = Wish {
            records: vec!["paint.exe".into()],
            countdown: 5,
            ..wish(false, When::Games)
        };
        let paint = |pid| Front {
            pid,
            exe: "paint.exe".into(),
            window: 50,
            ..desk()
        };
        let mut lab = Lab::new(chosen);
        assert_eq!(lab.hear(News::Front(desk())), []);
        // Nobody asked for it, so nothing is counted down.
        let out = lab.hear(News::Front(paint(4)));
        assert!(starts(&out) && out.contains(&Do::Watch(4)));
        assert_eq!(lab.ready(), [Do::Tell(Command::Record)]);
        assert_eq!(lab.r.run.as_ref().unwrap().source, window(50));
        lab.hear(News::Said(Event::RecordingStarted("a.mp4".into())));
        // It goes on without it in front, and ends with it.
        lab.hear(News::Front(desk()));
        assert_eq!(lab.wait(500), []);
        assert_eq!(lab.hear(News::Gone(4)), [Do::Tell(Command::Record)]);
        // Its window went with it: once is enough.
        assert_eq!(lab.hear(gone(50)), []);
        assert_eq!(lab.wait(10), []);
        lab.hear(News::Said(Event::RecordingSaved("a.mp4".into())));

        // One that the user ends does not begin again.
        assert!(starts(&lab.hear(News::Front(paint(5)))));
        lab.ready();
        lab.hear(News::Said(Event::RecordingStarted("b.mp4".into())));
        lab.hear(News::Asked(Ask::Record));
        let out = lab.hear(News::Said(Event::RecordingSaved("b.mp4".into())));
        assert!(out.contains(&Do::Stop));
        lab.hear(News::Front(desk()));
        assert_eq!(lab.hear(News::Front(paint(5))), []);
        // One the user began while it runs is the user's to end.
        lab.hear(News::Asked(Ask::Record));
        lab.wait(5);
        lab.ready();
        lab.hear(News::Said(Event::RecordingStarted("c.mp4".into())));
        assert_eq!(lab.hear(News::Gone(5)), []);
    }

    #[test]
    fn a_replay_for_games_runs_while_there_is_one() {
        let mut lab = Lab::new(wish(true, When::Games));
        assert_eq!(lab.r.state(), State::Waiting);
        assert_eq!(lab.r.due(lab.now), None, "nothing to wait for");
        let out = lab.hear(News::Front(game(7)));
        assert!(starts(&out) && out.contains(&Do::Watch(7)));
        let Some(Do::Start(_, options)) = out.last() else {
            panic!("{out:?}");
        };
        assert_eq!(options.source, window(70));
        assert_eq!(lab.ready(), []);
        assert_eq!(lab.r.state(), State::Keeping);

        // A glance away stops nothing; two seconds do.
        assert_eq!(lab.hear(News::Front(desk())), []);
        assert_eq!(lab.wait(1), []);
        assert_eq!(lab.hear(News::Front(game(7))), []);
        lab.hear(News::Front(desk()));
        assert_eq!(lab.wait(3), [Do::Tell(Command::Pause)]);
        assert_eq!(lab.r.state(), State::Paused);
        let back = lab.hear(News::Front(game(7)));
        assert_eq!(back, [Do::Tell(Command::Resume)]);

        // Ten minutes away, and it is let go.
        lab.hear(News::Front(desk()));
        assert_eq!(lab.wait(599), [Do::Tell(Command::Pause)]);
        assert_eq!(lab.wait(2), [Do::Stop]);
        assert_eq!(lab.r.state(), State::Waiting);
        assert_eq!(lab.r.due(lab.now), None);
    }

    #[test]
    fn a_game_that_ended_leaves_a_minute_for_its_last_moments() {
        let mut lab = Lab::new(wish(true, When::Games));
        lab.hear(News::Front(game(7)));
        lab.ready();
        assert_eq!(lab.hear(News::Gone(8)), []);
        lab.hear(News::Gone(7));
        assert_eq!(lab.wait(30), [Do::Tell(Command::Pause)]);
        // Nothing is captured for it.
        let save = lab.hear(News::Asked(Ask::Save(Some(30))));
        assert_eq!(save, [Do::Tell(Command::Save(Some(30)))]);
        let saved = Event::Saved("a.mp4".into());
        lab.hear(News::Said(saved));
        assert_eq!(lab.wait(31), [Do::Stop]);

        // The same game started again has another process, and is another.
        assert!(starts(&lab.hear(News::Front(game(9)))));
    }

    /// Only one look-out is kept for each, however often they change.
    #[test]
    fn two_games_are_each_watched_once() {
        let mut lab = Lab::new(wish(true, When::Games));
        lab.hear(News::Front(game(7)));
        lab.ready();
        let out = lab.hear(News::Front(game(9)));
        assert_eq!(out, [Do::Watch(9), turned(window(90))]);
        assert_eq!(lab.hear(News::Front(game(7))), [turned(window(70))]);
        assert_eq!(lab.hear(News::Front(game(9))), [turned(window(90))]);
        lab.hear(News::Gone(7));
        assert_eq!(lab.r.state(), State::Keeping);
    }

    /// Its window is recorded, and nothing else of the desktop.
    #[test]
    fn a_replay_for_chosen_apps_runs_for_them_alone() {
        let mut lab = Lab::new(wish(true, When::Apps));
        assert_eq!(lab.hear(News::Front(game(7))), []);
        let paint = Front {
            exe: "paint.exe".into(),
            ..desk()
        };
        let out = lab.hear(News::Front(paint));
        assert!(starts(&out));
        lab.ready();
        assert_eq!(lab.r.run.as_ref().unwrap().source, window(5));
        lab.hear(News::Front(desk()));
        assert_eq!(lab.wait(3), [Do::Tell(Command::Pause)]);
        // Not one of them any more.
        let mut other = wish(true, When::Apps);
        other.apps.clear();
        lab.hear(News::Wish(Box::new(other)));
        assert_eq!(lab.wait(700), [Do::Stop]);
    }

    /// The window that closes is not followed by the desktop.
    #[test]
    fn the_replay_of_a_closed_window_keeps_what_it_has() {
        let mut lab = Lab::new(wish(true, When::Games));
        lab.hear(News::Front(game(7)));
        lab.ready();
        assert_eq!(lab.hear(gone(1)), [], "one it had before");
        assert_eq!(lab.hear(gone(70)), [Do::Tell(Command::Pause)]);
        assert_eq!(lab.wait(20), []);
        // The game opened another, for the full screen.
        let full = Front {
            window: 71,
            ..game(7)
        };
        let out = lab.hear(News::Front(full));
        assert_eq!(out, [turned(window(71)), Do::Tell(Command::Resume)]);
        // One that could not be captured is tried again when it is back.
        lab.hear(gone(71));
        lab.hear(News::Front(desk()));
        let full = Front {
            window: 71,
            ..game(7)
        };
        let out = lab.hear(News::Front(full));
        assert_eq!(out, [turned(window(71)), Do::Tell(Command::Resume)]);
    }

    #[test]
    fn a_save_with_nothing_kept_says_why() {
        let ask = || News::Asked(Ask::Save(None));
        let mut lab = Lab::new(wish(false, When::Games));
        assert_eq!(lab.hear(ask()), [Do::Show(Shown::ReplayOff)]);
        let mut lab = Lab::new(wish(true, When::Games));
        assert_eq!(lab.hear(ask()), [Do::Show(Shown::NothingYet)]);
    }

    /// Without the replay the recorder runs for what was asked, and no
    /// longer.
    #[test]
    fn one_recording_runs_and_ends_the_recorder() {
        let mut lab = Lab::new(wish(false, When::Games));
        assert_eq!(lab.r.state(), State::Off);
        assert!(starts(&lab.hear(News::Asked(Ask::Record))));
        assert_eq!(lab.ready(), [Do::Tell(Command::Record)]);
        let began = Event::RecordingStarted("a.mp4".into());
        assert_eq!(lab.hear(News::Said(began)).len(), 1);
        assert_eq!(lab.r.state(), State::Recording);
        assert_eq!(lab.wait(4000), []);
        // Twice in a hurry is once.
        let end = lab.hear(News::Asked(Ask::Record));
        assert_eq!(end, [Do::Tell(Command::Record)]);
        let saved = Event::RecordingSaved("a.mp4".into());
        let out = lab.hear(News::Said(saved));
        assert_eq!(out.last(), Some(&Do::Stop));
        assert_eq!(lab.r.state(), State::Off);
    }

    /// The program a screenshot's recorder is asked for.
    fn shot_of(out: &[Do]) -> &Source {
        let [Do::Shoot(options)] = out else {
            panic!("{out:?}");
        };
        &options.source
    }

    /// No recorder starts for one, with its sound and its encoder.
    #[test]
    fn a_screenshot_is_taken_beside_what_runs() {
        let mut lab = Lab::new(wish(false, When::Games));
        lab.hear(News::Front(desk()));
        let out = lab.hear(News::Asked(Ask::Screenshot));
        assert_eq!(*shot_of(&out), screen());
        assert_eq!(lab.r.state(), State::Off);
        let out = lab.hear(News::Asked(Ask::ShotOfWindow));
        let front = Source::Window {
            handle: 5,
            inside: false,
        };
        assert_eq!(*shot_of(&out), front);
        let part = Source::parse("part:DISPLAY1:1,2,30,40").unwrap_or_default();
        let out = lab.hear(News::Asked(Ask::ShotOf(part.clone())));
        assert_eq!(*shot_of(&out), part);
        // No window is in front.
        lab.hear(News::Front(Front {
            screen: ONE.into(),
            ..Front::default()
        }));
        let out = lab.hear(News::Asked(Ask::ShotOfWindow));
        assert_eq!(*shot_of(&out), screen());

        // Of the game that is captured: at once, from what is there.
        let mut lab = Lab::new(wish(true, When::Games));
        lab.hear(News::Front(game(7)));
        let out = lab.hear(News::Asked(Ask::Screenshot));
        assert_eq!(*shot_of(&out), window(70), "it only starts");
        lab.ready();
        let shot = [Do::Tell(Command::Screenshot)];
        assert_eq!(lab.hear(News::Asked(Ask::Screenshot)), shot);
        // The replay goes on whatever a screenshot is of.
        lab.hear(News::Front(desk()));
        let out = lab.hear(News::Asked(Ask::Screenshot));
        assert_eq!(*shot_of(&out), screen());
        assert_eq!(lab.wait(3), [Do::Tell(Command::Pause)]);
        lab.hear(News::Front(game(7)));
        assert_eq!(lab.hear(News::Asked(Ask::Screenshot)), shot);
    }

    /// Ended before the recorder said that it began.
    #[test]
    fn a_recording_ended_at_once_leaves_nothing_running() {
        let mut lab = Lab::new(wish(false, When::Games));
        lab.hear(News::Asked(Ask::Record));
        lab.hear(News::Asked(Ask::Record));
        let out = lab.ready();
        assert_eq!(out, [Do::Tell(Command::Record), Do::Tell(Command::Record)]);
        lab.hear(News::Said(Event::RecordingStarted("a.mp4".into())));
        let out = lab.hear(News::Said(Event::RecordingSaved("a.mp4".into())));
        assert_eq!(out.last(), Some(&Do::Stop));
    }

    /// What is in front is what is recorded, also beside a game that was
    /// left; and none of it is in that game's replay.
    #[test]
    fn beside_a_game_that_was_left_the_screen_is_recorded() {
        let mut lab = Lab::new(wish(true, When::Games));
        lab.hear(News::Front(game(7)));
        lab.ready();
        lab.hear(News::Front(desk()));
        lab.wait(3);
        let out = lab.hear(News::Asked(Ask::Record));
        assert_eq!(out, [turned(screen()), Do::Tell(Command::Record)]);
        lab.hear(News::Said(Event::RecordingStarted("a.mp4".into())));
        lab.hear(News::Asked(Ask::Record));
        let out = lab.hear(News::Said(Event::RecordingSaved("a.mp4".into())));
        assert_eq!(out[1..], [Do::Tell(Command::Pause)]);

        let back = lab.hear(News::Front(game(7)));
        assert_eq!(back, [turned(window(70)), Do::Tell(Command::Resume)]);
    }

    /// A game that closes its window for another goes on; one that ended
    /// ends its recording.
    #[test]
    fn a_recording_ends_with_its_game() {
        let mut lab = Lab::new(wish(false, When::Games));
        lab.hear(News::Front(game(7)));
        lab.hear(News::Asked(Ask::Record));
        lab.ready();
        lab.hear(News::Said(Event::RecordingStarted("a.mp4".into())));
        assert_eq!(lab.hear(gone(70)), []);
        let full = Front {
            window: 71,
            ..game(7)
        };
        assert_eq!(lab.hear(News::Front(full)), [turned(window(71))]);
        assert_eq!(lab.wait(60), []);
        lab.hear(gone(71));
        lab.hear(News::Front(desk()));
        assert_eq!(lab.wait(2), []);
        assert_eq!(lab.wait(2), [Do::Tell(Command::Record)]);
        assert_eq!(lab.wait(60), []);
        let out = lab.hear(News::Said(Event::RecordingSaved("a.mp4".into())));
        assert_eq!(out.last(), Some(&Do::Stop));
    }

    #[test]
    fn a_recording_that_a_crash_cut_off_is_made_whole() {
        let mut lab = Lab::new(wish(false, When::Games));
        lab.hear(News::Asked(Ask::Record));
        lab.ready();
        lab.hear(News::Said(Event::RecordingStarted("a.mp4".into())));
        assert_eq!(lab.hear(News::Ended(lab.number)), [Do::Mend]);
        assert_eq!(lab.r.state(), State::Off);
    }

    #[test]
    fn a_volume_changes_without_another_recorder() {
        let mut lab = Lab::new(wish(true, When::Always));
        lab.ready();
        let mut wish = wish(true, When::Always);
        wish.options.gains = [0.5, 1.0];
        let out = lab.hear(News::Wish(Box::new(wish.clone())));
        assert_eq!(out, [Do::Tell(Command::Gain(Voice::Pc, 0.5))]);
        wish.options.seconds = 30;
        let out = lab.hear(News::Wish(Box::new(wish)));
        assert!(out[0] == Do::Stop && starts(&out));
    }

    /// Another folder or other names emptied the replay, and nobody was
    /// told.
    #[test]
    fn what_is_kept_is_not_lost_for_a_files_name() {
        let mut lab = Lab::new(wish(true, When::Always));
        lab.ready();
        let mut other = wish(true, When::Always);
        other.options.folder = "clips".into();
        assert!(!lab.r.waits());
        assert_eq!(lab.hear(News::Wish(Box::new(other.clone()))), []);
        assert!(lab.r.waits());
        // A part of it is saved: the rest is still there.
        let saved = || News::Said(Event::Saved("a.mp4".into()));
        lab.hear(News::Asked(Ask::Save(Some(30))));
        assert_eq!(lab.hear(saved()).len(), 1);
        assert!(lab.r.waits());
        // All of it is: the next clips are as the settings are now.
        lab.hear(News::Asked(Ask::Save(None)));
        let out = lab.hear(saved());
        assert_eq!(out[1], Do::Stop);
        let Some(Do::Start(_, options)) = out.last() else {
            panic!("{out:?}");
        };
        assert_eq!(options.folder, other.options.folder);
        assert!(!lab.r.waits());
        lab.ready();
        // Saved before the change, it has new moments since.
        lab.hear(News::Asked(Ask::Save(None)));
        assert_eq!(lab.hear(saved()).len(), 1);
        other.options.folder = "more".into();
        assert_eq!(lab.hear(News::Wish(Box::new(other))), []);
        assert!(lab.r.waits());
    }

    /// What does not wait: a recording and a screenshot are as the settings
    /// are when they are asked for.
    #[test]
    fn a_recording_and_a_screenshot_go_where_files_go_now() {
        let mut lab = Lab::new(wish(true, When::Always));
        lab.hear(News::Front(desk()));
        lab.ready();
        let mut other = wish(true, When::Always);
        other.options.folder = "clips".into();
        lab.hear(News::Wish(Box::new(other)));
        let out = lab.hear(News::Asked(Ask::Screenshot));
        assert_eq!(*shot_of(&out), screen());
        let out = lab.hear(News::Asked(Ask::Record));
        assert!(out[0] == Do::Stop && starts(&out), "{out:?}");
        assert_eq!(lab.ready(), [Do::Tell(Command::Record)]);
    }

    /// A recording goes on whatever is in front, with what it began with.
    #[test]
    fn a_recording_stays_with_its_game() {
        let mut lab = Lab::new(wish(true, When::Games));
        lab.hear(News::Front(game(7)));
        lab.ready();
        lab.hear(News::Asked(Ask::Record));
        lab.hear(News::Said(Event::RecordingStarted("a.mp4".into())));
        assert_eq!(lab.hear(News::Front(desk())), []);
        assert_eq!(lab.wait(500), []);
        // Another game, and other settings, wait too.
        let other = lab.hear(News::Front(game(9)));
        assert_eq!(other, [Do::Watch(9)]);
        let mut wish = wish(true, When::Games);
        wish.options.seconds = 300;
        assert_eq!(lab.hear(News::Wish(Box::new(wish))), []);
        lab.hear(News::Asked(Ask::Record));
        let saved = Event::RecordingSaved("a.mp4".into());
        let out = lab.hear(News::Said(saved));
        assert_eq!(out[1], Do::Stop);
        assert!(starts(&out[2..]), "{out:?}");
    }

    /// A drive that fills up ends the recording, which is saved.
    #[test]
    fn a_full_drive_is_told_and_the_recorder_goes() {
        let mut lab = Lab::new(wish(false, When::Games));
        lab.hear(News::Asked(Ask::Record));
        lab.ready();
        lab.hear(News::Said(Event::RecordingStarted("a.mp4".into())));
        let full = Event::Full("a.mp4".into());
        assert_eq!(
            lab.hear(News::Said(full.clone())),
            [Do::Show(Shown::Said(full.clone()))]
        );
        let saved = Event::RecordingSaved("a.mp4".into());
        assert_eq!(lab.hear(News::Said(saved)).last(), Some(&Do::Stop));
        // Refused from the start.
        lab.hear(News::Asked(Ask::Record));
        lab.ready();
        assert_eq!(lab.hear(News::Said(full)).last(), Some(&Do::Stop));
    }

    #[test]
    fn always_follows_what_is_in_front() {
        let mut lab = Lab::new(wish(true, When::Always));
        assert_eq!(lab.number, 1);
        lab.ready();
        assert_eq!(lab.hear(News::Front(desk())), [turned(screen())]);
        assert_eq!(lab.hear(News::Front(game(7))), [turned(window(70))]);
        assert_eq!(lab.hear(gone(70)), [turned(screen())]);
        assert_eq!(lab.hear(News::Front(desk())), []);
        assert_eq!(lab.r.due(lab.now), None);
    }

    fn chosen(source: &Source, front: Front) -> News {
        News::Front(Front {
            pin: Some(source.clone()),
            ..front
        })
    }

    #[test]
    fn what_the_user_chose_stays_whatever_is_in_front() {
        let mut lab = Lab::new(wish(true, When::Always));
        lab.ready();
        let second = Source::Screen("DISPLAY2".into());
        let out = lab.hear(chosen(&second, desk()));
        assert_eq!(out, [turned(second.clone())]);
        assert_eq!(lab.hear(chosen(&second, game(7))), []);
        // Nothing chosen any more: the game in front.
        assert_eq!(lab.hear(News::Front(game(7))), [turned(window(70))]);
    }

    #[test]
    fn a_chosen_window_that_closes_is_chosen_no_longer() {
        let theirs = Source::Window {
            handle: 44,
            inside: false,
        };
        let mut lab = Lab::new(wish(true, When::Always));
        lab.ready();
        assert_eq!(lab.hear(chosen(&theirs, desk())), [turned(theirs.clone())]);
        let closed = News::Said(Event::SourceGone(theirs.clone()));
        assert_eq!(lab.hear(closed), [turned(screen())]);
        // The word of it comes later than the next window in front.
        assert_eq!(lab.hear(chosen(&theirs, game(7))), [turned(window(70))]);

        // A recording of it ends with it.
        let mut lab = Lab::new(wish(false, When::Games));
        lab.hear(chosen(&theirs, desk()));
        lab.hear(News::Asked(Ask::Record));
        lab.ready();
        lab.hear(News::Said(Event::RecordingStarted("a.mp4".into())));
        assert_eq!(lab.r.taken(), Some(theirs.clone()));
        assert_eq!(lab.hear(chosen(&theirs, game(7))), []);
        assert_eq!(lab.hear(News::Said(Event::SourceGone(theirs))), []);
        assert_eq!(lab.wait(4), [Do::Tell(Command::Record)]);
    }

    #[test]
    fn the_meters_are_asked_for_while_they_are_shown() {
        let mut lab = Lab::new(wish(true, When::Always));
        assert_eq!(lab.hear(News::Asked(Ask::Meters(true))), []);
        let on = Do::Tell(Command::Meters(true));
        assert!(lab.ready().contains(&on));
        let levels = lab.hear(News::Said(Event::Levels([0.5, 0.25])));
        assert_eq!(levels, [Do::Levels([0.5, 0.25])]);
        let off = lab.hear(News::Asked(Ask::Meters(false)));
        assert_eq!(off, [Do::Tell(Command::Meters(false))]);
    }

    /// A recorder that ends at once is tried three times, further and
    /// further apart, and again when it is asked for.
    #[test]
    fn a_recorder_that_does_not_start_is_not_tried_forever() {
        let mut lab = Lab::new(wish(true, When::Always));
        for tries in 1..3 {
            assert_eq!(lab.number, tries);
            assert_eq!(lab.hear(News::Ended(lab.number)), []);
            assert!(starts(&lab.wait(5 * u64::from(tries) + 1)));
        }
        lab.hear(News::Asked(Ask::Record));
        let out = lab.hear(News::Ended(lab.number));
        // Asked for in between: it counts from there.
        assert_eq!(out, []);
        lab.wait(20);
        assert_eq!(lab.hear(News::Ended(lab.number)), []);
        lab.wait(20);
        let out = lab.hear(News::Ended(lab.number));
        assert_eq!(out, [Do::Show(Shown::NoStart)]);
        assert_eq!(lab.r.state(), State::Failed);
        let number = lab.number;
        assert_eq!(lab.wait(3600), []);
        assert_eq!(lab.number, number);
        assert!(starts(&lab.hear(News::Asked(Ask::Record))));
        // An old one's end is no news.
        assert_eq!(lab.hear(News::Ended(1)), []);
    }

    #[test]
    fn a_muted_sound_stays_muted_in_the_next_run() {
        let mut lab = Lab::new(wish(true, When::Always));
        lab.ready();
        let mute = Do::Tell(Command::Gain(Voice::Mic, 0.0));
        let out = lab.hear(News::Asked(Ask::Mute(Voice::Mic)));
        assert_eq!(
            out,
            [Do::Show(Shown::Muted(Voice::Mic, true)), mute.clone()]
        );
        lab.wait(60);
        lab.hear(News::Ended(lab.number));
        assert_eq!(lab.number, 2);
        assert_eq!(lab.ready(), [mute]);
        let out = lab.hear(News::Asked(Ask::Mute(Voice::Mic)));
        assert_eq!(out[1], Do::Tell(Command::Gain(Voice::Mic, 1.0)));
    }
}
