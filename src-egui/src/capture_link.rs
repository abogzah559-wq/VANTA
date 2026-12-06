//! The app's side of the capture: runs `vanta-capture.exe` while the
//! instant replay is on (or for one recording or screenshot), sends it the
//! shortcuts' and the panel's commands and keeps what it reports for the
//! Capture page and the panel.

use crate::hub::Front;
use crate::lock_ext::LockSafe;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tzt_capture::protocol::{Command, Event, Keep, Options};
use tzt_core::{debug, settings};

/// What the user asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    SaveReplay,
    Record,
    Screenshot,
}

/// The last thing the capture saved.
#[derive(Debug, Clone)]
pub struct Saved {
    pub kind: Request,
    pub path: PathBuf,
    pub at: Instant,
}

/// What the Capture page and the panel show.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// The capture process is up and capturing.
    pub running: bool,
    /// Video size and bitrate, once running.
    pub video: Option<(u32, u32, u32)>,
    pub sound: bool,
    /// The recording running, since when.
    pub recording: Option<(PathBuf, Instant)>,
    pub last: Option<Saved>,
    /// The last error, and when.
    pub error: Option<(String, Instant)>,
    /// How much the replay holds: what it had when it last paused, and
    /// since when it has been filling again.
    pub kept_before: Duration,
    pub filling_since: Option<Instant>,
    /// The replay is on but only for games, and none is in front or was
    /// lately: nothing runs.
    pub waiting: bool,
    /// The game left the front: the replay keeps what it has and captures
    /// nothing until the game is back.
    pub paused: bool,
    /// The replay is kept in memory (not on a drive), once running.
    pub memory: bool,
    /// How many seconds the replay keeps (fewer than asked when the memory
    /// limit is short), once running.
    pub seconds: u32,
    /// Windows Security's controlled folder access refused a save: the
    /// capture page offers to allow the capture program.
    pub blocked_by_security: bool,
}

/// What the tray says about the capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mark {
    /// Nothing runs and nothing is waited for.
    #[default]
    Off,
    /// The replay is on and waits for a game.
    Waiting,
    /// The screen is being captured.
    Capturing,
    /// The replay keeps what it has; the game is not in front.
    Paused,
}

/// Set when what the capture is doing changed; the app's window takes it
/// (`state_changed`) and brings the tray up to date.
static CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True once after each change of what the capture is doing.
pub fn state_changed() -> bool {
    CHANGED.swap(false, std::sync::atomic::Ordering::AcqRel)
}

impl Status {
    pub fn mark(&self) -> Mark {
        if self.paused {
            Mark::Paused
        } else if self.capturing() {
            Mark::Capturing
        } else if self.waiting {
            Mark::Waiting
        } else {
            Mark::Off
        }
    }

    /// How far back the replay reaches now.
    pub fn kept(&self) -> Duration {
        self.kept_before + self.filling_since.map_or(Duration::ZERO, |t| t.elapsed())
    }

    /// The screen is being captured for the replay right now.
    pub fn capturing(&self) -> bool {
        self.running && self.filling_since.is_some()
    }
}

/// What the link's thread sleeps on.
enum Msg {
    Request(Request),
    /// From the capture process.
    Event(Event),
    /// The capture process started as number `.0` closed its output.
    Ended(u32),
    /// The settings changed.
    Settings,
    /// A game came to the front or left it.
    Front(Front),
    /// The game with this process id ended.
    GameGone(u32),
}

pub struct CaptureLink {
    tx: Sender<Msg>,
    status: Arc<Mutex<Status>>,
}

static LINK: OnceLock<CaptureLink> = OnceLock::new();

/// The running link, once [`start`] ran.
pub fn get() -> Option<&'static CaptureLink> {
    LINK.get()
}

impl CaptureLink {
    pub fn request(&self, r: Request) {
        let _ = self.tx.send(Msg::Request(r));
    }

    pub fn status(&self) -> Status {
        self.status.lock_safe().clone()
    }

    /// After the capture program was allowed to save.
    pub fn clear_security_block(&self) {
        let mut st = self.status.lock_safe();
        st.blocked_by_security = false;
        st.error = None;
    }
}

/// Where clips go when no folder is chosen: Videos\VANTA.
pub fn default_folder() -> PathBuf {
    videos_folder().join("VANTA")
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn videos_folder() -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Videos, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: the returned string is copied, then freed once.
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None) {
            let path = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0.cast()));
            if !path.is_empty() {
                return PathBuf::from(path);
            }
        }
    }
    std::env::var_os("USERPROFILE")
        .map_or_else(|| PathBuf::from("."), |h| PathBuf::from(h).join("Videos"))
}

#[cfg(not(windows))]
fn videos_folder() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), |h| PathBuf::from(h).join("Videos"))
}

/// Opens a file or folder with its usual program (a clip in the video
/// player, the folder in Explorer).
pub fn open_path(path: &Path) {
    #[cfg(windows)]
    #[allow(unsafe_code)]
    {
        use windows::core::{w, HSTRING};
        let target = HSTRING::from(path.as_os_str());
        // SAFETY: NUL-terminated strings that outlive the call; no window.
        unsafe {
            windows::Win32::UI::Shell::ShellExecuteW(
                None,
                w!("open"),
                &target,
                None,
                None,
                windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// Shows the file in its folder, selected.
pub fn show_in_folder(path: &Path) {
    crate::shell_select::show_in_folder(path);
}

/// The notification for an event, if it gets one.
pub fn toast(e: &Event) {
    use crate::i18n::tr;
    // The game it came from (its folder), as the NVIDIA app says it.
    let name = |p: &PathBuf| {
        p.parent()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    let (title, message) = match e {
        Event::Saved(p) => (tr("Clip saved"), name(p)),
        Event::RecordingStarted(_) => (
            tr("Recording"),
            tr("Press the shortcut again to stop").to_owned(),
        ),
        Event::RecordingSaved(p) => (tr("Recording saved"), name(p)),
        Event::Screenshot(p) => (tr("Screenshot saved"), name(p)),
        Event::Error(msg) if msg == SECURITY_BLOCK => (
            tr("Windows Security blocked the save"),
            tr("Open VANTA → Capture and press “Allow VANTA to save”").to_owned(),
        ),
        Event::Error(msg) if msg == "replay-off" => (
            tr("Instant replay is off"),
            tr("Turn it on in VANTA → Capture to save clips").to_owned(),
        ),
        Event::Error(msg) if msg == REPLAY_IDLE => (
            tr("Nothing to save yet"),
            tr("Instant replay starts when a game is in front").to_owned(),
        ),
        Event::Error(msg) => (tr("Capture"), msg.clone()),
        Event::Ready { .. } => return,
    };
    let kind = match e {
        Event::Error(_) => Notice::Problem,
        Event::RecordingStarted(_) => Notice::Recording,
        _ => Notice::Done,
    };
    show_notice(title, &message, kind);
}

/// The error a save gets while Windows Security's controlled folder access
/// keeps the capture out of its folder.
pub const SECURITY_BLOCK: &str = "security-block";

/// The error a save gets while the replay waits for a game.
pub const REPLAY_IDLE: &str = "replay-idle";

/// What kind of on-screen notice: its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Done,
    Recording,
    Problem,
}

/// One on-screen notice: title, line, kind, since when.
pub type NoticeItem = (String, String, Notice, Instant);

static NOTICES: Mutex<Vec<NoticeItem>> = Mutex::new(Vec::new());

/// Queues a notice for the on-screen toast (it shows over games, where
/// Windows' own notifications don't).
pub fn show_notice(title: &str, message: &str, kind: Notice) {
    // The master switch silences everything; while recording, what is only
    // good news waits (it would be filmed).
    if !crate::alerts::all_on() || (kind == Notice::Done && crate::alerts::quiet_for_recording()) {
        return;
    }
    let mut q = NOTICES.lock_safe();
    q.retain(|n| n.3.elapsed() < Duration::from_secs(4));
    q.push((title.to_owned(), message.to_owned(), kind, Instant::now()));
    if q.len() > 3 {
        q.remove(0);
    }
}

/// The notices still showing (newest last).
pub fn notices() -> Vec<NoticeItem> {
    let mut q = NOTICES.lock_safe();
    q.retain(|n| n.3.elapsed() < Duration::from_millis(3200));
    q.clone()
}

/// Bits per pixel per frame for a quality name.
pub fn quality_bpp(quality: &str) -> f64 {
    match quality {
        "standard" => 0.06,
        "best" => 0.16,
        _ => 0.1,
    }
}

/// The capture's options from the settings.
pub fn options(s: &settings::Settings, dir: &Path) -> Options {
    let folder = if s.capture_folder.trim().is_empty() {
        default_folder()
    } else {
        PathBuf::from(s.capture_folder.trim())
    };
    let keep = Keep::parse(&s.capture_keep);
    // The drive folder: the one chosen, or VANTA's own.
    let buffer = if s.capture_buffer_folder.trim().is_empty() {
        dir.join("replay")
    } else {
        PathBuf::from(s.capture_buffer_folder.trim()).join("VANTA replay")
    };
    Options {
        monitor: usize::from(s.capture_monitor),
        fps: s.capture_fps.clamp(30, 144),
        seconds: s.capture_seconds.clamp(15, 1200),
        quality: quality_bpp(&s.capture_quality),
        max_height: s.capture_max_height,
        sound: s.capture_sound,
        mic: if s.capture_mic {
            s.capture_mic_volume.clamp(0.1, 2.0)
        } else {
            0.0
        },
        cursor: s.capture_cursor,
        folder,
        buffer: (keep != Keep::Memory).then_some(buffer),
        keep,
        memory_mb: s.capture_memory_mb.clamp(128, 8192),
    }
}

/// The drive folder the replay was last told to use (the chosen one, when
/// one is chosen), for [`clear_buffers`].
static BUFFER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Removes what a replay kept on the drive left behind: the pieces in
/// VANTA's own folder and in the folder chosen for it, and that folder
/// once it is empty. Pieces of a capture still running are in use and
/// stay. Part of "Reset everything".
pub fn clear_buffers(dir: &Path) {
    let chosen = BUFFER.lock_safe().clone();
    for folder in [Some(dir.join("replay")), chosen].into_iter().flatten() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("replay-") && name.ends_with(".bin") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        // Only when nothing else is in it.
        let _ = std::fs::remove_dir(&folder);
    }
}

/// What the link reads from the settings.
struct Config {
    /// The instant replay is switched on.
    replay: bool,
    /// It captures only while a game is in front.
    games_only: bool,
    opts: Options,
}

impl Config {
    fn read(settings: &Arc<Mutex<settings::Settings>>, dir: &Path) -> Self {
        let s = settings.lock_safe();
        let opts = options(&s, dir);
        BUFFER.lock_safe().clone_from(&opts.buffer);
        Self {
            replay: s.capture_replay,
            games_only: s.capture_when != "always",
            opts,
        }
    }
}

/// The game left the front for this long before the replay pauses (a
/// glance at another window, VANTA's own panel, does not stop it).
const PAUSE_AFTER: Duration = Duration::from_secs(2);
/// Paused this long with the game still not back, the replay is let go
/// (and its memory with it).
const END_AFTER_LEFT: Duration = Duration::from_secs(600);
/// After the game ended there is this long to save its last moments.
const END_AFTER_GONE: Duration = Duration::from_secs(60);

/// The game the replay runs for, when it captures only games.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Session {
    /// There is one: the replay runs (or is paused) for it.
    active: bool,
    pid: u32,
    /// When it left the front; `None` while it is in front.
    left: Option<Instant>,
    /// When its process ended.
    gone: Option<Instant>,
}

impl Session {
    /// What is in front changed. True when a game not seen yet took the
    /// front (its process is then watched for its end).
    fn front(&mut self, front: &Front, now: Instant) -> bool {
        if front.game {
            let new = !self.active || self.pid != front.pid;
            *self = Self {
                active: true,
                pid: front.pid,
                left: None,
                gone: None,
            };
            new
        } else {
            if self.active && self.left.is_none() {
                self.left = Some(now);
            }
            false
        }
    }

    /// The process `pid` ended.
    fn ended(&mut self, pid: u32, now: Instant) {
        if self.active && self.pid == pid {
            self.left.get_or_insert(now);
            self.gone = Some(now);
        }
    }

    /// When the replay pauses, if the game stays away.
    fn pause_at(&self) -> Option<Instant> {
        self.left.map(|t| t + PAUSE_AFTER)
    }

    /// When the replay is let go, if the game stays away.
    fn end_at(&self) -> Option<Instant> {
        let left = self.left.map(|t| t + END_AFTER_LEFT);
        let gone = self.gone.map(|t| t + END_AFTER_GONE);
        match (left, gone) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn paused(&self, now: Instant) -> bool {
        self.pause_at().is_some_and(|t| now >= t)
    }

    /// Lets the session go once its time is up.
    fn tick(&mut self, now: Instant) {
        if self.end_at().is_some_and(|t| now >= t) {
            *self = Self::default();
        }
    }
}

struct Running {
    child: Child,
    stdin: ChildStdin,
    opts: Options,
    started: Instant,
}

impl Running {
    fn send(&mut self, c: &Command) -> bool {
        writeln!(self.stdin, "{}", c.line()).is_ok() && self.stdin.flush().is_ok()
    }

    fn stop(mut self) {
        let _ = self.send(&Command::Quit);
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn(opts: &Options, dir: &Path, link: &Sender<Msg>, number: u32) -> std::io::Result<Running> {
    let exe = std::env::current_exe()?
        .parent()
        .map(|d| d.join("vanta-capture.exe"))
        .unwrap_or_default();
    let mut cmd = Process::new(&exe);
    cmd.args(opts.args())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| std::io::Error::other("no input"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("no output"))?;
    let tx = link.clone();
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            match Event::parse(&line) {
                Some(e) => {
                    if tx.send(Msg::Event(e)).is_err() {
                        return;
                    }
                }
                None => debug::append_debug_log(&dir, &format!("capture: {line}")),
            }
        }
        // Its output closed: it has ended, or is about to.
        let _ = tx.send(Msg::Ended(number));
    });
    Ok(Running {
        child,
        stdin,
        opts: opts.clone(),
        started: Instant::now(),
    })
}

/// Tells the link when the game `pid` ends: a thread asleep on the process
/// until then.
fn watch_exit(pid: u32, link: &Sender<Msg>) {
    #[cfg(windows)]
    #[allow(unsafe_code)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
        };
        let tx = link.clone();
        let _ = std::thread::Builder::new()
            .name("game-exit".into())
            .spawn(move || {
                // SAFETY: a handle opened here, waited on and closed.
                unsafe {
                    if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                        WaitForSingleObject(h, INFINITE);
                        let _ = CloseHandle(h);
                        let _ = tx.send(Msg::GameGone(pid));
                    }
                }
            });
    }
    #[cfg(not(windows))]
    let _ = (pid, link);
}

/// Starts the link's thread. `on_event` runs for each event (a toast, a
/// repaint), `on_state` when what the capture is doing changed (the tray's
/// mark).
pub fn start(
    settings: Arc<Mutex<settings::Settings>>,
    dir: PathBuf,
    on_event: impl Fn(&Event) + Send + 'static,
    on_state: impl Fn() + Send + 'static,
) {
    let (tx, rx) = mpsc::channel();
    let status = Arc::new(Mutex::new(Status::default()));
    if LINK
        .set(CaptureLink {
            tx: tx.clone(),
            status: Arc::clone(&status),
        })
        .is_err()
    {
        return;
    }
    // The link sleeps until one of these has news for it.
    {
        let tx = tx.clone();
        settings::on_change(move || {
            let _ = tx.send(Msg::Settings);
        });
    }
    {
        let tx = tx.clone();
        crate::hub::on_front(move |f| {
            let _ = tx.send(Msg::Front(f.clone()));
        });
    }
    let _ = std::thread::Builder::new()
        .name("capture".into())
        .spawn(move || run(&settings, &dir, &rx, &tx, &status, &on_event, &on_state));
}

fn command(r: Request) -> Command {
    match r {
        Request::SaveReplay => Command::Save(None),
        Request::Record => Command::Record,
        Request::Screenshot => Command::Screenshot,
    }
}

/// The link's thread: asleep until a request, an event from the capture,
/// a change of settings, a game coming or going, or the next thing due.
#[allow(clippy::too_many_lines)]
fn run(
    settings: &Arc<Mutex<settings::Settings>>,
    dir: &Path,
    rx: &Receiver<Msg>,
    tx: &Sender<Msg>,
    status: &Arc<Mutex<Status>>,
    on_event: &dyn Fn(&Event),
    on_state: &dyn Fn(),
) {
    let mut running: Option<Running> = None;
    // Counts the capture processes started, to tell whose end a late
    // `Ended` reports.
    let mut number = 0u32;
    let mut ready = false;
    let mut paused = false;
    // A recording was asked for and the capture has not answered yet.
    let mut record_asked = false;
    // Commands waiting for the capture to be ready.
    let mut pending: Vec<Request> = Vec::new();
    // Quick failures in a row (a missing encoder): stop retrying after 3.
    let mut fails = 0u32;
    let mut retry_at = Instant::now();
    // Started only for a recording or screenshot (since when): ends once
    // that is done.
    let mut one_off: Option<Instant> = None;
    let mut cfg = Config::read(settings, dir);
    let mut front = crate::hub::front();
    let mut session = Session::default();
    let mut shown = (false, false, false, false);
    let mut msg: Option<Msg> = None;
    loop {
        let now = Instant::now();
        // The replay is meant to be running (or paused) now.
        let replay_now =
            |cfg: &Config, session: &Session| cfg.replay && (!cfg.games_only || session.active);
        match msg.take() {
            None => {}
            Some(Msg::Request(r)) => {
                if r == Request::SaveReplay && !replay_now(&cfg, &session) {
                    let why = if cfg.replay {
                        REPLAY_IDLE
                    } else {
                        "replay-off"
                    };
                    status.lock_safe().error = Some((why.into(), now));
                    on_event(&Event::Error(why.into()));
                } else {
                    pending.push(r);
                }
            }
            Some(Msg::Settings) => {
                cfg = Config::read(settings, dir);
                fails = 0;
            }
            Some(Msg::Front(f)) => front = f,
            Some(Msg::GameGone(pid)) => {
                session.ended(pid, now);
                // Until Windows says what is in front now, it is not that.
                if front.pid == pid {
                    front = Front::default();
                }
            }
            Some(Msg::Ended(n)) => {
                if n == number {
                    if let Some(mut r) = running.take() {
                        let code = r.child.wait().ok();
                        let quick = r.started.elapsed() < Duration::from_secs(10);
                        debug::log_warn(dir, &format!("capture ended ({code:?})"));
                        ready = false;
                        paused = false;
                        record_asked = false;
                        let mut st = status.lock_safe();
                        st.running = false;
                        st.recording = None;
                        st.paused = false;
                        st.kept_before = Duration::ZERO;
                        st.filling_since = None;
                        crate::alerts::set_recording(false);
                        if quick {
                            fails += 1;
                            retry_at = now + Duration::from_secs(5 * u64::from(fails));
                        }
                    }
                }
            }
            Some(Msg::Event(e)) => {
                let mut st = status.lock_safe();
                match &e {
                    Event::Ready {
                        width,
                        height,
                        bitrate,
                        sound,
                        memory,
                        seconds,
                    } => {
                        ready = true;
                        paused = false;
                        fails = 0;
                        st.running = true;
                        st.paused = false;
                        st.video = Some((*width, *height, *bitrate));
                        st.sound = *sound;
                        st.memory = *memory;
                        st.seconds = *seconds;
                        st.kept_before = Duration::ZERO;
                        st.filling_since = Some(now);
                    }
                    Event::Saved(p) => {
                        st.last = Some(Saved {
                            kind: Request::SaveReplay,
                            path: p.clone(),
                            at: now,
                        });
                    }
                    Event::Screenshot(p) => {
                        st.last = Some(Saved {
                            kind: Request::Screenshot,
                            path: p.clone(),
                            at: now,
                        });
                    }
                    Event::RecordingStarted(p) => {
                        record_asked = false;
                        // The capture came out of its pause by itself.
                        if std::mem::take(&mut paused) {
                            st.paused = false;
                            st.filling_since = Some(now);
                        }
                        st.recording = Some((p.clone(), now));
                        crate::alerts::set_recording(true);
                    }
                    Event::RecordingSaved(p) => {
                        record_asked = false;
                        st.recording = None;
                        crate::alerts::set_recording(false);
                        st.last = Some(Saved {
                            kind: Request::Record,
                            path: p.clone(),
                            at: now,
                        });
                    }
                    Event::Error(msg) => {
                        record_asked = false;
                        debug::log_warn(dir, &format!("capture: {msg}"));
                        st.error = Some((msg.clone(), now));
                        if crate::folder_guard::blocked(msg) {
                            st.blocked_by_security = true;
                        }
                    }
                }
                if matches!(
                    e,
                    Event::Saved(_) | Event::RecordingSaved(_) | Event::Screenshot(_)
                ) {
                    st.blocked_by_security = false;
                }
                let blocked = st.blocked_by_security;
                drop(st);
                let e = match e {
                    Event::Error(_) if blocked => Event::Error(SECURITY_BLOCK.to_owned()),
                    other => other,
                };
                on_event(&e);
            }
        }

        // The game the replay runs for.
        if cfg.replay && cfg.games_only {
            if (front.game || session.active) && session.front(&front, now) {
                watch_exit(front.pid, tx);
                fails = 0;
            }
            session.tick(now);
        } else {
            session = Session::default();
        }
        let recording = status.lock_safe().recording.is_some();
        let replay = replay_now(&cfg, &session);
        let wanted = replay || recording || !pending.is_empty();

        // Changed settings: start again with them (not mid-recording).
        if running.as_ref().is_some_and(|r| r.opts != cfg.opts) && !recording {
            if let Some(r) = running.take() {
                r.stop();
            }
        }
        if !wanted {
            if let Some(r) = running.take() {
                r.stop();
            }
            one_off = None;
        }
        if running.is_none() {
            if ready || paused {
                ready = false;
                paused = false;
                record_asked = false;
                let mut st = status.lock_safe();
                st.running = false;
                st.paused = false;
                st.kept_before = Duration::ZERO;
                st.filling_since = None;
            }
            if wanted {
                if fails >= 3 {
                    if !pending.is_empty() {
                        pending.clear();
                        let msg = "the capture could not start".to_string();
                        status.lock_safe().error = Some((msg.clone(), now));
                        on_event(&Event::Error(msg));
                    }
                } else if now >= retry_at {
                    number += 1;
                    match spawn(&cfg.opts, dir, tx, number) {
                        Ok(r) => {
                            one_off = (!replay).then_some(now);
                            running = Some(r);
                        }
                        Err(e) => {
                            fails += 1;
                            retry_at = now + Duration::from_secs(5);
                            debug::log_warn(dir, &format!("capture: start failed: {e}"));
                        }
                    }
                }
            }
        } else if ready {
            if let Some(r) = &mut running {
                for p in pending.drain(..) {
                    record_asked |= p == Request::Record;
                    r.send(&command(p));
                }
                // The game is not in front: keep what there is, capture
                // nothing. Never during a recording or a one-off run.
                let pause =
                    replay && cfg.games_only && session.paused(now) && !recording && !record_asked;
                if pause != paused {
                    paused = pause;
                    r.send(if pause {
                        &Command::Pause
                    } else {
                        &Command::Resume
                    });
                    let mut st = status.lock_safe();
                    st.paused = pause;
                    if pause {
                        st.kept_before = st.kept();
                        st.filling_since = None;
                    } else {
                        st.filling_since = Some(now);
                    }
                }
            }
            // A one-off run ends once its recording or screenshot is done.
            if let (Some(since), false, false) = (one_off, replay, recording) {
                let idle = pending.is_empty() && {
                    let st = status.lock_safe();
                    let done = st.last.as_ref().is_some_and(|l| l.at > since);
                    // A missing sound is reported but the picture still
                    // runs: only a real failure ends the run early.
                    let failed = st
                        .error
                        .as_ref()
                        .is_some_and(|e| e.1 > since && !e.0.starts_with("sound:"));
                    (done || failed) && since.elapsed() > Duration::from_secs(3)
                };
                if idle {
                    if let Some(r) = running.take() {
                        r.stop();
                    }
                    ready = false;
                    one_off = None;
                    status.lock_safe().running = false;
                }
            }
        }

        // What the tray and the page show.
        let now_shown = {
            let mut st = status.lock_safe();
            st.waiting = cfg.replay && cfg.games_only && !session.active;
            (st.capturing(), st.paused, st.waiting, recording)
        };
        if now_shown != shown {
            shown = now_shown;
            CHANGED.store(true, std::sync::atomic::Ordering::Release);
            on_state();
        }

        // Asleep until there is news, or until the next thing is due.
        let mut due: Option<Instant> = None;
        let mut by = |t: Option<Instant>| {
            if let Some(t) = t.filter(|t| *t > now) {
                due = Some(due.map_or(t, |d| d.min(t)));
            }
        };
        if wanted && running.is_none() && fails < 3 {
            by(Some(retry_at));
        }
        if session.active {
            by(session.pause_at());
            by(session.end_at());
        }
        if running.is_some() {
            by(one_off.map(|t| t + Duration::from_millis(3100)));
        }
        let next = match due {
            Some(t) => match rx.recv_timeout(t.saturating_duration_since(Instant::now())) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => break,
            },
        };
        msg = next;
    }
    if let Some(r) = running.take() {
        r.stop();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_follow_the_settings() {
        let mut s = settings::Settings::default();
        s.capture_seconds = 5;
        s.capture_fps = 240;
        s.capture_quality = "best".into();
        s.capture_folder = r"D:\Clips".into();
        let o = options(&s, Path::new("app"));
        assert_eq!(o.seconds, 15);
        assert_eq!(o.fps, 144);
        assert_eq!(o.quality, 0.16);
        assert_eq!(o.folder, PathBuf::from(r"D:\Clips"));
        assert_eq!(o.buffer, Some(Path::new("app").join("replay")));
        assert_eq!(o.keep, Keep::Auto);
        s.capture_keep = "memory".into();
        assert_eq!(options(&s, Path::new("app")).buffer, None);
        s.capture_keep = "drive".into();
        s.capture_buffer_folder = r"E:\Scratch".into();
        let o = options(&s, Path::new("app"));
        assert_eq!(o.keep, Keep::Drive);
        assert_eq!(o.buffer, Some(PathBuf::from(r"E:\Scratch\VANTA replay")));
    }

    fn game(pid: u32) -> Front {
        Front {
            game: true,
            pid,
            exe: "game.exe".into(),
        }
    }

    #[test]
    fn clearing_the_buffers_removes_replay_pieces_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("vanta-buffers-{}", std::process::id()));
        let replay = dir.join("replay");
        std::fs::create_dir_all(&replay).unwrap();
        std::fs::write(replay.join("replay-123-1.bin"), b"x").unwrap();
        std::fs::write(replay.join("replay-123-2.bin"), b"x").unwrap();
        clear_buffers(&dir);
        assert!(!replay.exists(), "an emptied folder goes too");

        // Something that is not a replay piece stays, and so does its folder.
        std::fs::create_dir_all(&replay).unwrap();
        std::fs::write(replay.join("replay-9-1.bin"), b"x").unwrap();
        std::fs::write(replay.join("notes.txt"), b"x").unwrap();
        clear_buffers(&dir);
        assert!(!replay.join("replay-9-1.bin").exists());
        assert!(replay.join("notes.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_tray_mark_follows_what_the_capture_does() {
        let mut st = Status::default();
        assert_eq!(st.mark(), Mark::Off);
        st.waiting = true;
        assert_eq!(st.mark(), Mark::Waiting);
        st.waiting = false;
        st.running = true;
        st.filling_since = Some(Instant::now());
        assert_eq!(st.mark(), Mark::Capturing);
        // Paused: what was kept stays, nothing is added.
        st.kept_before = Duration::from_secs(40);
        st.filling_since = None;
        st.paused = true;
        assert_eq!(st.mark(), Mark::Paused);
        assert_eq!(st.kept(), Duration::from_secs(40));
    }

    #[test]
    fn a_session_starts_with_a_game_and_pauses_when_it_leaves_the_front() {
        let t0 = Instant::now();
        let mut s = Session::default();
        assert!(!s.front(&Front::default(), t0));
        assert!(!s.active);
        assert!(s.front(&game(7), t0), "a new game is watched");
        assert!(!s.front(&game(7), t0), "the same game is not watched twice");
        assert!(s.active && !s.paused(t0));

        // A glance away does not pause; two seconds do.
        s.front(&Front::default(), t0);
        assert!(!s.paused(t0 + Duration::from_secs(1)));
        assert!(s.paused(t0 + PAUSE_AFTER));
        // Back in front: running again, nothing due.
        s.front(&game(7), t0 + Duration::from_secs(30));
        assert!(!s.paused(t0 + Duration::from_secs(40)));
        assert_eq!(s.end_at(), None);
    }

    #[test]
    fn a_session_ends_a_while_after_the_game_left_or_soon_after_it_closed() {
        let t0 = Instant::now();
        let mut s = Session::default();
        s.front(&game(7), t0);
        s.front(&Front::default(), t0);
        s.tick(t0 + END_AFTER_LEFT - Duration::from_secs(1));
        assert!(s.active);
        s.tick(t0 + END_AFTER_LEFT);
        assert!(!s.active);

        // The game closing leaves a minute to save its last moments.
        let mut s = Session::default();
        s.front(&game(7), t0);
        s.ended(8, t0);
        assert_eq!(s.end_at(), None, "another program ending changes nothing");
        s.ended(7, t0);
        assert!(s.paused(t0 + PAUSE_AFTER));
        s.tick(t0 + END_AFTER_GONE - Duration::from_secs(1));
        assert!(s.active);
        s.tick(t0 + END_AFTER_GONE);
        assert_eq!(s, Session::default());
    }

    #[test]
    fn the_master_switch_silences_on_screen_notices() {
        let title = "master-switch-test-notice";
        crate::alerts::set_all(false);
        show_notice(title, "", Notice::Done);
        let shown_while_off = notices().iter().any(|n| n.0 == title);
        crate::alerts::set_all(true);
        show_notice(title, "", Notice::Done);
        let shown_while_on = notices().iter().any(|n| n.0 == title);
        assert!(!shown_while_off);
        assert!(shown_while_on);
    }

    #[test]
    fn an_empty_folder_is_videos() {
        let s = settings::Settings::default();
        assert!(options(&s, Path::new("x")).folder.ends_with("VANTA"));
    }
}
