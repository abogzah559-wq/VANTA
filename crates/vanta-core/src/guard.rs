//! The guard (`01` §10): `vanta-guard.exe` watches `vanta.exe` while the
//! app holds state Windows must get back if it dies (S1's taskbar, M's
//! microphone, a cursor clip). This module is what the two share: the
//! events that link them, the guard's arguments, how it ended, and the
//! record of what the app holds.
//!
//! The app records what it holds ([`hold`], [`release`]) in a small file
//! per process, and starts a guard while anything is recorded
//! ([`Link::start`]). The guard gives everything recorded back when the
//! app ends and when the panic-restore hotkey is pressed, then ends. Three
//! events link the two, named after the app's process and link
//! ([`event`]): the guard sets [`READY`] once it watches and [`PANIC`]
//! after the hotkey; the app sets [`STOP`] when nothing is held any more.

#![allow(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The guard's program, next to `vanta.exe`.
pub const PROGRAM: &str = "vanta-guard.exe";

/// Given to a `vanta.exe` the guard started again after it died.
pub const RECOVERED: &str = "--recovered";

/// A started-again app that dies this soon is left off (`01` §10).
pub const LEFT_OFF_WITHIN: Duration = Duration::from_secs(60);

/// The guard watches.
pub const READY: &str = "Ready";

/// First of the arguments: start the guard with the others, and end with
/// its process id ([`Link::start`]).
pub const APART: &str = "--apart";
/// The guard gave everything back after the panic-restore hotkey: the app
/// hides every surface.
pub const PANIC: &str = "Panic";
/// Nothing is held any more: the guard ends.
pub const STOP: &str = "Stop";

/// What the guard starts VANTA with, in a process of its own, after the
/// panic-restore hotkey: the microphone gets back what it was before VANTA
/// (`06` M7), whatever the app that hangs there is doing.
pub const MICROPHONE_BACK: &str = "--microphone-back";

/// The tag and group of the toast the guard shows when it leaves the app
/// off: a later one takes an earlier one's place.
pub const TOAST_TAG: &str = "left-off";
pub const TOAST_GROUP: &str = "guard";

/// The name of the event `what` of link `link` of process `pid`. A
/// process links a new guard each time it starts holding something again,
/// so an ending guard's events are never taken for the next one's.
pub fn event(pid: u32, link: u32, what: &str) -> String {
    format!(r"Local\VANTA.Guard.{pid}.{link}.{what}")
}

/// What the guard is told: `--watch <pid> <link> <data folder> [--recovered]
/// [--left-off <title> <text>] --start <program> [<argument>...]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    /// The app's process.
    pub pid: u32,
    /// Which of the process's links (see [`event`]).
    pub link: u32,
    /// The app's data folder: the record of what it holds ([`held_file`])
    /// and its log.
    pub dir: PathBuf,
    /// The app was itself started again by a guard.
    pub recovered: bool,
    /// The toast shown when the app is left off, in the app's language.
    pub left_off: Option<(String, String)>,
    /// How to start the app again: its program and arguments
    /// ([`RECOVERED`] is added).
    pub start: Vec<OsString>,
}

impl Watch {
    /// The guard's command line, without its program.
    pub fn args(&self) -> Vec<OsString> {
        let mut out: Vec<OsString> = vec![
            "--watch".into(),
            self.pid.to_string().into(),
            self.link.to_string().into(),
            self.dir.clone().into_os_string(),
        ];
        if self.recovered {
            out.push(RECOVERED.into());
        }
        if let Some((title, text)) = &self.left_off {
            out.extend(["--left-off".into(), title.into(), text.into()]);
        }
        out.push("--start".into());
        out.extend(self.start.iter().cloned());
        out
    }

    /// Reads [`Watch::args`] back.
    pub fn parse(args: &[OsString]) -> Option<Watch> {
        let mut rest = args.iter();
        if rest.next()?.to_str()? != "--watch" {
            return None;
        }
        let pid = rest.next()?.to_str()?.parse().ok()?;
        let link = rest.next()?.to_str()?.parse().ok()?;
        let dir = PathBuf::from(rest.next()?);
        let mut watch = Watch {
            pid,
            link,
            dir,
            recovered: false,
            left_off: None,
            start: Vec::new(),
        };
        loop {
            match rest.next()?.to_str()? {
                RECOVERED if !watch.recovered => watch.recovered = true,
                "--left-off" if watch.left_off.is_none() => {
                    let title = rest.next()?.to_str()?.to_owned();
                    let text = rest.next()?.to_str()?.to_owned();
                    watch.left_off = Some((title, text));
                }
                "--start" => {
                    watch.start = rest.cloned().collect();
                    return (!watch.start.is_empty()).then_some(watch);
                }
                _ => return None,
            }
        }
    }
}

/// How the guard ended: its exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Outcome {
    /// The app quit (exit code 0): given back, not started again.
    Quit = 0,
    /// The app died: given back and started again.
    Restarted = 1,
    /// The app, itself started again, died within [`LEFT_OFF_WITHIN`]:
    /// given back, left off, the toast shown.
    LeftOff = 2,
    /// The app ended with Windows' session: given back, not started again.
    SessionEnding = 3,
    /// The app holds nothing any more ([`STOP`]).
    Stopped = 4,
    /// The panic-restore hotkey: given back, the app told ([`PANIC`]).
    Panicked = 5,
    /// Not the guard's arguments.
    Arguments = 10,
    /// The app could not be watched (gone already, or its link): given
    /// back.
    Unwatched = 11,
    /// Starting the app again failed: given back.
    StartFailed = 12,
}

impl Outcome {
    const ALL: [Outcome; 9] = [
        Outcome::Quit,
        Outcome::Restarted,
        Outcome::LeftOff,
        Outcome::SessionEnding,
        Outcome::Stopped,
        Outcome::Panicked,
        Outcome::Arguments,
        Outcome::Unwatched,
        Outcome::StartFailed,
    ];

    pub fn from_code(code: u32) -> Option<Outcome> {
        Outcome::ALL.into_iter().find(|o| *o as u32 == code)
    }
}

/// What to do after the app ended with `code` having run `ran` (`01`
/// §10): started again once; a started-again app that dies within
/// [`LEFT_OFF_WITHIN`] is left off; never when it quit or the session
/// ends.
pub fn after_exit(code: u32, recovered: bool, ran: Duration, session_ending: bool) -> Outcome {
    if code == 0 {
        Outcome::Quit
    } else if session_ending {
        Outcome::SessionEnding
    } else if recovered && ran < LEFT_OFF_WITHIN {
        Outcome::LeftOff
    } else {
        Outcome::Restarted
    }
}

/// State the app holds that Windows must get back if it dies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Held {
    /// The cursor clipped to this rectangle (screen pixels). Released only
    /// while it is still this one: a game may have clipped it since.
    CursorClip {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    },
    /// Windows' taskbar, hidden for the VANTA bar (`04` S1.1): shown
    /// again, its auto-hide setting put back from the ledger.
    Taskbar,
    /// Windows' taskbar set to hide by itself while a window fills its
    /// screen (`07` P2's handy extras): the setting put back from the
    /// ledger.
    AutoHide,
    /// Windows' own transitions, off for the windows the bar shows while
    /// its minimise effect is on (`04` S1.9): given back to every window
    /// (Muelle's guard does so).
    Transitions,
    /// VANTA's effect on the microphone (`06` M1). It stays when VANTA
    /// ends; only the panic-restore hotkey takes it away (`06` M7).
    Microphone,
}

/// The record of what process `pid` holds, in the app's data folder.
pub fn held_file(dir: &Path, pid: u32) -> PathBuf {
    dir.join("guard").join(format!("held-{pid}.json"))
}

/// What process `pid` holds (nothing when there is no record).
pub fn held(dir: &Path, pid: u32) -> Vec<Held> {
    std::fs::read(held_file(dir, pid))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write_held(dir: &Path, pid: u32, all: &[Held]) -> std::io::Result<()> {
    let file = held_file(dir, pid);
    if all.is_empty() {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec(all).map_err(std::io::Error::other)?;
    crate::settings::write_whole(&file, bytes).map_err(std::io::Error::other)
}

/// Records that this process holds `what`: call before taking it, once its
/// guard is ready ([`Link::wait_ready`]). Returns everything held.
pub fn hold(dir: &Path, what: Held) -> std::io::Result<Vec<Held>> {
    let pid = std::process::id();
    let mut all = held(dir, pid);
    if !all.contains(&what) {
        all.push(what);
    }
    write_held(dir, pid, &all)?;
    Ok(all)
}

/// Records that this process gave `what` back: call after giving it.
/// Returns what is still held.
pub fn release(dir: &Path, what: &Held) -> std::io::Result<Vec<Held>> {
    let pid = std::process::id();
    let mut all = held(dir, pid);
    all.retain(|h| h != what);
    write_held(dir, pid, &all)?;
    Ok(all)
}

/// Gives back what process `pid` held and removes its record (the
/// guard); `shell` gives back what `vanta-shell` holds (Windows' taskbar,
/// the windows' transitions: that crate is above this one). Returns what
/// was given back.
#[cfg(windows)]
pub fn give_back(dir: &Path, pid: u32, shell: impl Fn(&Held) -> bool) -> Vec<Held> {
    let all = held(dir, pid);
    let back: Vec<Held> = all
        .into_iter()
        .filter(|h| match h {
            Held::Taskbar | Held::AutoHide | Held::Transitions | Held::Microphone => shell(h),
            Held::CursorClip { .. } => win::give_back(h),
        })
        .collect();
    let _ = write_held(dir, pid, &[]);
    back
}

/// The app's side of one link to a guard: its events, made before the
/// guard starts. Dropping it tells the guard to end ([`STOP`]).
#[cfg(windows)]
pub struct Link {
    ready: win::Event,
    panic: win::Event,
    stop: win::Event,
    /// Starts the guard, and gives its process.
    start: std::sync::Mutex<Option<std::thread::JoinHandle<Option<win::Process>>>>,
}

/// What a link says ([`Link::wait`]).
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    /// The panic-restore hotkey was pressed.
    Panic,
    /// It was stopped.
    Stopped,
    /// The guard's process is gone though nobody stopped it.
    Gone,
}

#[cfg(windows)]
impl Link {
    /// Makes the events of `watch` (its process must be this one) and
    /// starts `guard` watching. The guard is started on a thread of its
    /// own: starting a program can take a second at sign-in, and only
    /// what [`Link::wait_ready`] guards needs to wait for it.
    pub fn start(guard: &Path, watch: &Watch) -> std::io::Result<Link> {
        let name = |what| event(watch.pid, watch.link, what);
        let mut link = Link {
            ready: win::Event::create(&name(READY))?,
            panic: win::Event::create(&name(PANIC))?,
            stop: win::Event::create(&name(STOP))?,
            start: std::sync::Mutex::default(),
        };
        let guard = guard.to_owned();
        let (args, dir) = (watch.args(), watch.dir.clone());
        let start = std::thread::Builder::new()
            .name("vanta-guard-start".into())
            .spawn(move || {
                use std::os::windows::process::CommandExt;
                const DETACHED_PROCESS: u32 = 0x0000_0008;
                const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
                // The one started here starts the guard and ends, its exit
                // code the guard's id: who ends VANTA with all it started
                // (Task Manager's "End process tree") does not end what
                // gives Windows its taskbar back.
                let first = std::process::Command::new(guard)
                    .arg(APART)
                    .args(args)
                    .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
                    .status();
                match first {
                    Ok(status) => status
                        .code()
                        .and_then(|pid| win::Process::open(pid.cast_unsigned())),
                    Err(e) => {
                        let what = format!("the guard could not be started: {e}");
                        crate::debug::log_error(&dir, &what);
                        None
                    }
                }
            })?;
        link.start = std::sync::Mutex::new(Some(start));
        Ok(link)
    }

    /// Whether the guard watches, waiting at most `limit`. Blocks: call it
    /// off the UI thread. Without a guard nothing gives Windows back what
    /// the app holds if it dies, so it must not take it.
    pub fn wait_ready(&self, limit: Duration) -> bool {
        self.ready.wait(limit)
    }

    /// Waits until the panic-restore hotkey is pressed, the link is stopped
    /// or the guard ends otherwise. Blocks: for a thread of its own, once.
    pub fn wait(&self) -> Said {
        let start = self
            .start
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let guard = start.and_then(|s| s.join().ok()).flatten();
        // In this order: a guard that said something ends right after.
        let mut all = vec![self.panic.handle(), self.stop.handle()];
        all.extend(guard.as_ref().map(win::Process::handle));
        match win::first_of(&all, None) {
            Some(0) => Said::Panic,
            Some(2) => Said::Gone,
            _ => Said::Stopped,
        }
    }

    /// Tells the guard to end: nothing is held any more.
    pub fn stop(&self) {
        self.stop.set();
    }
}

#[cfg(windows)]
impl Drop for Link {
    fn drop(&mut self) {
        self.stop.set();
    }
}

#[cfg(windows)]
pub mod win {
    //! The Windows side: named events, and giving back what was held.

    use super::Held;
    use std::time::Duration;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, RECT, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        CreateEventW, OpenEventW, OpenProcess, SetEvent, WaitForMultipleObjects,
        WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE, PROCESS_SYNCHRONIZE,
        SYNCHRONIZATION_SYNCHRONIZE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{ClipCursor, GetClipCursor};

    /// A named event, closed when dropped.
    #[derive(Debug)]
    pub struct Event(HANDLE);

    // SAFETY: an event handle may be waited on and set from any thread.
    unsafe impl Send for Event {}
    // SAFETY: as above; the handle is only closed by Drop.
    unsafe impl Sync for Event {}

    impl Event {
        /// Makes `name`, manual reset, not set.
        pub fn create(name: &str) -> std::io::Result<Event> {
            // SAFETY: a name of ours; the handle is closed by Drop.
            unsafe { CreateEventW(None, true, false, &HSTRING::from(name)) }
                .map(Event)
                .map_err(std::io::Error::other)
        }

        /// Opens `name`, made by the other side, to wait on and set it.
        pub fn open(name: &str) -> std::io::Result<Event> {
            // SAFETY: as above.
            unsafe {
                OpenEventW(
                    EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
                    false,
                    &HSTRING::from(name),
                )
            }
            .map(Event)
            .map_err(std::io::Error::other)
        }

        pub fn set(&self) -> bool {
            // SAFETY: a live event handle.
            unsafe { SetEvent(self.0) }.is_ok()
        }

        /// Whether it is set, waiting at most `limit`.
        pub fn wait(&self, limit: Duration) -> bool {
            // SAFETY: a live event handle.
            unsafe { WaitForSingleObject(self.0, millis(Some(limit))) == WAIT_OBJECT_0 }
        }

        pub fn handle(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY: the handle this value owns, closed once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// A process to wait for the end of, closed when dropped.
    pub struct Process(HANDLE);

    // SAFETY: a process handle may be waited on from any thread, and is only
    // closed by Drop.
    unsafe impl Send for Process {}

    impl Process {
        pub(super) fn open(pid: u32) -> Option<Process> {
            // SAFETY: the handle is closed by Drop.
            unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
                .map(Process)
                .ok()
        }

        pub(super) fn handle(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: the handle this value owns, closed once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// Milliseconds to wait: `None` and what does not fit are for ever.
    fn millis(limit: Option<Duration>) -> u32 {
        limit
            .and_then(|l| u32::try_from(l.as_millis()).ok())
            .unwrap_or(INFINITE)
    }

    /// Which of `events` is set (the first, when several are), waiting at
    /// most `limit` (`None`: for ever).
    pub fn first_set(events: &[&Event], limit: Option<Duration>) -> Option<usize> {
        first_of(&events.iter().map(|e| e.0).collect::<Vec<_>>(), limit)
    }

    /// The same of handles their owners keep open meanwhile.
    pub(super) fn first_of(handles: &[HANDLE], limit: Option<Duration>) -> Option<usize> {
        // SAFETY: live handles, by the callers.
        let woke = unsafe { WaitForMultipleObjects(handles, false, millis(limit)) };
        let i = woke.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        (i < handles.len()).then_some(i)
    }

    /// The cursor's clip now (the whole screen when none).
    pub fn clip() -> Option<RECT> {
        let mut r = RECT::default();
        // SAFETY: a valid out slot.
        unsafe { GetClipCursor(&mut r) }.ok().map(|()| r)
    }

    /// Gives `held` back when it is still VANTA's; whether it was.
    pub(super) fn give_back(held: &Held) -> bool {
        match *held {
            Held::CursorClip {
                left,
                top,
                right,
                bottom,
            } => {
                let ours = RECT {
                    left,
                    top,
                    right,
                    bottom,
                };
                if clip() != Some(ours) {
                    return false;
                }
                // SAFETY: no rectangle: the clip is released.
                unsafe { ClipCursor(None) }.is_ok()
            }
            Held::Taskbar | Held::AutoHide | Held::Transitions | Held::Microphone => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arguments_read_back() {
        let watch = Watch {
            pid: 42,
            link: 3,
            dir: r"D:\data\ölçü".into(),
            recovered: true,
            left_off: Some(("VANTA".into(), "Off, «لأن»".into())),
            start: vec![r"C:\A B\vanta.exe".into(), "--x".into()],
        };
        assert_eq!(Watch::parse(&watch.args()), Some(watch.clone()));
        let plain = Watch {
            recovered: false,
            left_off: None,
            ..watch
        };
        assert_eq!(Watch::parse(&plain.args()), Some(plain));
        let bad = |s: &[&str]| {
            let v: Vec<OsString> = s.iter().map(Into::into).collect();
            assert_eq!(Watch::parse(&v), None, "{s:?}");
        };
        bad(&[]);
        bad(&["--watch", "x", "1", "d", "--start", "a"]);
        bad(&["--watch", "1", "d", "--start", "a"]);
        bad(&["--watch", "1", "1", "d"]);
        bad(&["--watch", "1", "1", "d", "--start"]);
        bad(&["--watch", "1", "1", "d", "--other", "--start", "a"]);
        bad(&[
            "--watch", "1", "1", "d", RECOVERED, RECOVERED, "--start", "a",
        ]);
        bad(&["--watch", "1", "1", "d", "--left-off", "t"]);
    }

    #[test]
    fn a_death_restarts_once_and_a_second_soon_after_leaves_it_off() {
        let soon = LEFT_OFF_WITHIN - Duration::from_secs(1);
        assert_eq!(after_exit(0, false, soon, false), Outcome::Quit);
        assert_eq!(after_exit(0, true, soon, false), Outcome::Quit);
        assert_eq!(after_exit(1, false, soon, false), Outcome::Restarted);
        assert_eq!(after_exit(0xC000_0409, true, soon, false), Outcome::LeftOff);
        assert_eq!(
            after_exit(1, true, LEFT_OFF_WITHIN, false),
            Outcome::Restarted
        );
        assert_eq!(after_exit(1, false, soon, true), Outcome::SessionEnding);
        for o in Outcome::ALL {
            assert_eq!(Outcome::from_code(o as u32), Some(o));
        }
        assert_eq!(Outcome::from_code(9), None);
    }

    #[test]
    fn what_is_held_is_recorded_and_released() {
        let dir = tempfile::tempdir().unwrap();
        let pid = std::process::id();
        let a = Held::CursorClip {
            left: 0,
            top: 0,
            right: 10,
            bottom: 10,
        };
        let b = Held::CursorClip {
            left: 1,
            top: 1,
            right: 5,
            bottom: 5,
        };
        assert!(held(dir.path(), pid).is_empty());
        hold(dir.path(), a.clone()).unwrap();
        hold(dir.path(), b.clone()).unwrap();
        assert_eq!(hold(dir.path(), a.clone()).unwrap(), [a.clone(), b.clone()]);
        assert_eq!(held(dir.path(), pid), [a.clone(), b.clone()]);
        assert_eq!(release(dir.path(), &a).unwrap(), std::slice::from_ref(&b));
        assert!(release(dir.path(), &b).unwrap().is_empty());
        assert!(
            !held_file(dir.path(), pid).exists(),
            "no record when nothing is held"
        );
    }

    /// The taskbar is given back by what the guard is handed, and is
    /// reported only when it was.
    #[cfg(windows)]
    #[test]
    fn the_taskbar_is_given_back_through_the_shell() {
        let dir = tempfile::tempdir().unwrap();
        let pid = std::process::id();
        assert_eq!(
            serde_json::to_string(&Held::Taskbar).unwrap(),
            r#"{"type":"taskbar"}"#
        );
        for shown in [true, false] {
            hold(dir.path(), Held::Taskbar).unwrap();
            let asked = std::cell::Cell::new(0);
            let back = give_back(dir.path(), pid, |h| {
                assert_eq!(*h, Held::Taskbar);
                asked.set(asked.get() + 1);
                shown
            });
            assert_eq!(asked.get(), 1);
            assert_eq!(back, if shown { vec![Held::Taskbar] } else { vec![] });
            assert!(!held_file(dir.path(), pid).exists());
        }
        assert_eq!(
            serde_json::to_string(&Held::Microphone).unwrap(),
            r#"{"type":"microphone"}"#
        );
    }

    /// A clip that is no longer VANTA's (a game's since) is left alone;
    /// the record goes either way.
    #[cfg(windows)]
    #[test]
    fn a_clip_that_is_not_vanta_s_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let pid = std::process::id();
        let now = win::clip().unwrap();
        let other = Held::CursorClip {
            left: now.left + 1,
            top: now.top + 1,
            right: now.left + 2,
            bottom: now.top + 2,
        };
        hold(dir.path(), other).unwrap();
        assert!(give_back(dir.path(), pid, |_| unreachable!(
            "nothing of the shell held"
        ))
        .is_empty());
        assert_eq!(win::clip(), Some(now));
        assert!(!held_file(dir.path(), pid).exists());
    }

    fn a_link(link: u32) -> (Watch, Link) {
        let watch = Watch {
            pid: std::process::id(),
            link,
            dir: std::env::temp_dir(),
            recovered: false,
            left_off: None,
            start: vec!["unused".into()],
        };
        // No guard program: only the events matter here.
        let made = Link::start(Path::new(r"Z:\no\vanta-guard.exe"), &watch).unwrap();
        (watch, made)
    }

    /// The guard ends when the link is stopped or goes.
    #[cfg(windows)]
    #[test]
    fn a_stopped_or_dropped_link_tells_the_guard_to_stop() {
        let (watch, link) = a_link(u32::MAX);
        let stop = win::Event::open(&event(watch.pid, watch.link, STOP)).unwrap();
        assert!(!stop.wait(Duration::ZERO));
        assert!(!link.wait_ready(Duration::ZERO));
        drop(link);
        assert!(stop.wait(Duration::ZERO));

        let (watch, link) = a_link(u32::MAX - 1);
        let stop = win::Event::open(&event(watch.pid, watch.link, STOP)).unwrap();
        link.stop();
        assert!(stop.wait(Duration::ZERO));
        assert!(matches!(link.wait(), Said::Stopped));
    }

    /// The hotkey wins over a stop that came after it.
    #[cfg(windows)]
    #[test]
    fn the_hotkey_is_seen_by_the_app() {
        let (watch, link) = a_link(u32::MAX - 2);
        let panic = win::Event::open(&event(watch.pid, watch.link, PANIC)).unwrap();
        panic.set();
        link.stop();
        assert!(matches!(link.wait(), Said::Panic));
        assert_eq!(win::first_set(&[&panic], Some(Duration::ZERO)), Some(0));
        let ready = win::Event::open(&event(watch.pid, watch.link, READY)).unwrap();
        assert_eq!(win::first_set(&[&ready], Some(Duration::ZERO)), None);
    }
}
