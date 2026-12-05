//! The app's side of the capture: runs `vanta-capture.exe` while the
//! instant replay is on (or for one recording or screenshot), sends it the
//! shortcuts' and the panel's commands and keeps what it reports for the
//! Capture page and the panel.

use crate::lock_ext::LockSafe;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tzt_capture::protocol::{Command, Event, Options};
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
    /// When the replay started filling (how far back it reaches yet).
    pub replay_since: Option<Instant>,
    /// Windows Security's controlled folder access refused a save: the
    /// capture page offers to allow the capture program.
    pub blocked_by_security: bool,
}

pub struct CaptureLink {
    tx: Sender<Request>,
    status: Arc<Mutex<Status>>,
}

static LINK: OnceLock<CaptureLink> = OnceLock::new();

/// The running link, once [`start`] ran.
pub fn get() -> Option<&'static CaptureLink> {
    LINK.get()
}

impl CaptureLink {
    pub fn request(&self, r: Request) {
        let _ = self.tx.send(r);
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
        buffer: (!s.capture_in_memory).then(|| dir.join("replay")),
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

fn spawn(opts: &Options, dir: &Path, events: &Sender<Event>) -> std::io::Result<Running> {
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
    let tx = events.clone();
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            match Event::parse(&line) {
                Some(e) => {
                    if tx.send(e).is_err() {
                        break;
                    }
                }
                None => debug::append_debug_log(&dir, &format!("capture: {line}")),
            }
        }
    });
    Ok(Running {
        child,
        stdin,
        opts: opts.clone(),
        started: Instant::now(),
    })
}

/// Starts the link's thread. `on_event` runs for each event (a toast, a
/// repaint).
pub fn start(
    settings: Arc<Mutex<settings::Settings>>,
    dir: PathBuf,
    on_event: impl Fn(&Event) + Send + 'static,
) {
    let (tx, rx) = mpsc::channel();
    let status = Arc::new(Mutex::new(Status::default()));
    if LINK
        .set(CaptureLink {
            tx,
            status: Arc::clone(&status),
        })
        .is_err()
    {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("capture".into())
        .spawn(move || run(&settings, &dir, &rx, &status, &on_event));
}

fn command(r: Request) -> Command {
    match r {
        Request::SaveReplay => Command::Save(None),
        Request::Record => Command::Record,
        Request::Screenshot => Command::Screenshot,
    }
}

fn run(
    settings: &Arc<Mutex<settings::Settings>>,
    dir: &Path,
    rx: &Receiver<Request>,
    status: &Arc<Mutex<Status>>,
    on_event: &dyn Fn(&Event),
) {
    let (ev_tx, ev_rx) = mpsc::channel::<Event>();
    let mut running: Option<Running> = None;
    let mut ready = false;
    // Commands waiting for the capture to be ready.
    let mut pending: Vec<Request> = Vec::new();
    // Quick failures in a row (a missing encoder): stop retrying after 3.
    let mut fails = 0u32;
    let mut retry_at = Instant::now();
    // Started only for a recording or screenshot (since when): ends once
    // that is done.
    let mut one_off: Option<Instant> = None;
    loop {
        let (want_replay, opts) = {
            let s = settings.lock_safe();
            (s.capture_replay, options(&s, dir))
        };
        let recording = status.lock_safe().recording.is_some();

        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(r) => {
                if r == Request::SaveReplay && !want_replay {
                    let e = Event::Error("replay-off".into());
                    status.lock_safe().error = Some(("replay-off".into(), Instant::now()));
                    on_event(&e);
                } else {
                    pending.push(r);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        // Events from the capture.
        while let Ok(e) = ev_rx.try_recv() {
            let mut st = status.lock_safe();
            match &e {
                Event::Ready {
                    width,
                    height,
                    bitrate,
                    sound,
                } => {
                    ready = true;
                    fails = 0;
                    st.running = true;
                    st.video = Some((*width, *height, *bitrate));
                    st.sound = *sound;
                    st.replay_since = want_replay.then(Instant::now);
                }
                Event::Saved(p) => {
                    st.last = Some(Saved {
                        kind: Request::SaveReplay,
                        path: p.clone(),
                        at: Instant::now(),
                    });
                }
                Event::Screenshot(p) => {
                    st.last = Some(Saved {
                        kind: Request::Screenshot,
                        path: p.clone(),
                        at: Instant::now(),
                    });
                }
                Event::RecordingStarted(p) => {
                    st.recording = Some((p.clone(), Instant::now()));
                    crate::alerts::set_recording(true);
                }
                Event::RecordingSaved(p) => {
                    st.recording = None;
                    crate::alerts::set_recording(false);
                    st.last = Some(Saved {
                        kind: Request::Record,
                        path: p.clone(),
                        at: Instant::now(),
                    });
                }
                Event::Error(msg) => {
                    debug::log_warn(dir, &format!("capture: {msg}"));
                    st.error = Some((msg.clone(), Instant::now()));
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

        // Has it ended on its own?
        if let Some(r) = &mut running {
            if let Ok(Some(code)) = r.child.try_wait() {
                let quick = r.started.elapsed() < Duration::from_secs(10);
                debug::log_warn(dir, &format!("capture ended ({code})"));
                running = None;
                ready = false;
                let mut st = status.lock_safe();
                st.running = false;
                st.recording = None;
                crate::alerts::set_recording(false);
                st.replay_since = None;
                if quick {
                    fails += 1;
                    retry_at = Instant::now() + Duration::from_secs(5 * u64::from(fails));
                }
            }
        }

        let wanted = want_replay || recording || !pending.is_empty();
        // Changed settings: start again with them (not mid-recording).
        if let Some(r) = &running {
            if r.opts != opts && !recording {
                if let Some(r) = running.take() {
                    r.stop();
                }
                ready = false;
                status.lock_safe().running = false;
            }
        }
        if !wanted {
            if let Some(r) = running.take() {
                r.stop();
                ready = false;
                let mut st = status.lock_safe();
                st.running = false;
                st.replay_since = None;
            }
            one_off = None;
            continue;
        }
        if running.is_none() {
            if fails >= 3 || Instant::now() < retry_at {
                if fails >= 3 && !pending.is_empty() {
                    pending.clear();
                    let msg = "the capture could not start".to_string();
                    status.lock_safe().error = Some((msg.clone(), Instant::now()));
                    on_event(&Event::Error(msg));
                }
                continue;
            }
            match spawn(&opts, dir, &ev_tx) {
                Ok(r) => {
                    one_off = (!want_replay).then(Instant::now);
                    running = Some(r);
                }
                Err(e) => {
                    fails += 1;
                    retry_at = Instant::now() + Duration::from_secs(5);
                    debug::log_warn(dir, &format!("capture: start failed: {e}"));
                }
            }
            continue;
        }
        if ready {
            if let Some(r) = &mut running {
                for p in pending.drain(..) {
                    r.send(&command(p));
                }
            }
            // A one-off run ends once its recording or screenshot is done.
            if let (Some(since), false, false) = (one_off, want_replay, recording) {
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
        s.capture_in_memory = true;
        assert_eq!(options(&s, Path::new("app")).buffer, None);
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
