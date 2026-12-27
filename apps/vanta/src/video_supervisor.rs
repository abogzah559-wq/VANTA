//! Runs the video background (`vanta-video`) — one player for every
//! screen, or one per screen when each has a video of its own — while the
//! settings ask for it.
//!
//! A thread of its own looks at the settings once a second, so this works
//! whether or not any window of the app is drawing. The player is started
//! with this process's id and exits by itself when the app goes away. A
//! player that keeps failing right after it starts — a video Windows can't
//! decode, say — is given up on after a few tries, until the video or the
//! switch changes.
//!
//! VANTA's Desktop page (`07` P3.1) uses [`follow`]: the videos it chose,
//! from the saved settings; Windows' picture quality is the page's own
//! (through the ledger), so it is left alone here.
//!
//! While a player runs, [`crate::video_pause`] says when it should pause
//! (`07` P3.4); the player is told by a line on its input, "pause" or
//! "play".
//!
//! A Wallpaper Engine wallpaper of the page's (`07` P3.3) plays here when
//! it is a video; the others go to Wallpaper Engine through
//! [`crate::engine_supervisor`], which this loop drives, paused with the
//! players.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vanta_core::{debug, settings};

use crate::lock_ext::LockSafe;

/// A player that exits within this long of starting failed.
const FAST_FAIL: Duration = Duration::from_secs(5);
/// How long what was read is good for when nothing says it changed.
const READ_AGAIN: Duration = Duration::from_secs(30);
/// Fast failures in a row after which it is no longer restarted.
const MAX_FAILS: u32 = 3;

/// The sibling `vanta-video.exe`.
pub fn player_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name("vanta-video.exe"))
}

/// What the supervisor decides from one look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Nothing,
    Start,
    Stop,
}

/// The decisions, apart from processes and clocks so they can be tested.
#[derive(Debug, Default)]
pub struct Supervisor {
    /// The video and switch the failure count belongs to.
    key: Option<(bool, String)>,
    fails: u32,
    started: Option<Instant>,
    running: bool,
    gave_up: bool,
}

impl Supervisor {
    /// `want`: the setting is on and the file is there; `running`: whether
    /// the player process is alive.
    pub fn step(&mut self, want: bool, path: &str, running: bool, now: Instant) -> Action {
        let key = (want, path.to_owned());
        if self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            self.fails = 0;
            self.gave_up = false;
        }
        // It was running and isn't: count a quick exit as a failure.
        if self.running && !running {
            self.running = false;
            if want
                && self
                    .started
                    .is_some_and(|t| now.duration_since(t) < FAST_FAIL)
            {
                self.fails += 1;
                if self.fails >= MAX_FAILS {
                    self.gave_up = true;
                }
            } else {
                self.fails = 0;
            }
        }
        match (want, running) {
            (true, false) if !self.gave_up => {
                self.running = true;
                self.started = Some(now);
                Action::Start
            }
            (false, true) => {
                self.running = false;
                Action::Stop
            }
            _ => Action::Nothing,
        }
    }

    /// True after the player failed too often to try again.
    pub fn gave_up(&self) -> bool {
        self.gave_up
    }
}

/// Starts the thread for VANTA: the videos the Desktop page chose, the
/// settings in `dir` read again each time they are saved.
pub fn follow(dir: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("video-background".into())
        .spawn(move || {
            let data = dir.clone();
            run(&dir, move || {
                let s = settings::load_settings(&data);
                let attached = vanta_core::desktop_background::screens();
                let screens: Vec<String> = attached.iter().map(|x| x.id.clone()).collect();
                let (shows, closes) = vanta_core::desktop::engine_asks(&s, &screens);
                // Where Wallpaper Engine shows VANTA's choice: what the
                // smart pause looks at for it.
                let shown: Vec<[i32; 4]> = attached
                    .iter()
                    .filter(|x| {
                        shows
                            .iter()
                            .any(|(on, _)| on.as_deref().is_none_or(|id| id == x.id))
                    })
                    .map(|x| x.rect)
                    .collect();
                Look {
                    videos: vanta_core::desktop::players(&s, &screens),
                    pause: vanta_core::desktop::pause(&s),
                    afresh: afresh(&s),
                    engine: Some((
                        crate::engine_supervisor::Ask {
                            shows,
                            closes,
                            paused: false,
                        },
                        screens,
                        shown,
                    )),
                }
            });
        });
}

/// The videos given up on (their player kept failing as it started),
/// and who is told when that list changes (the Desktop page).
static FAILED: Mutex<Vec<String>> = Mutex::new(Vec::new());
type Listener = Box<dyn Fn() + Send>;
static ON_FAILED: Mutex<Option<Listener>> = Mutex::new(None);

/// The videos given up on: Windows could not play them.
pub fn failed() -> Vec<String> {
    FAILED.lock_safe().clone()
}

/// `f` is called (on the supervisor's thread) when [`failed`] changes.
pub fn on_failed(f: impl Fn() + Send + 'static) {
    *ON_FAILED.lock_safe() = Some(Box::new(f));
}

/// Keeps [`failed`] as the slots have it; tells the listener of a change.
fn note_failed(now: Vec<String>) {
    let changed = {
        let mut failed = FAILED.lock_safe();
        let changed = *failed != now;
        *failed = now;
        changed
    };
    if changed {
        if let Some(f) = ON_FAILED.lock_safe().as_ref() {
            f();
        }
    }
}

/// What one look at the settings asks for: the videos, when they
/// pause, and what a player reads only as it starts (the card, HDR).
#[derive(Clone)]
struct Look {
    videos: Vec<(Option<String>, String)>,
    pause: vanta_core::desktop::Pause,
    afresh: (bool, bool),
    /// What Wallpaper Engine is asked for, on the attached screens, and
    /// the screens it shows it on (VANTA's Desktop page only).
    engine: Option<(crate::engine_supervisor::Ask, Vec<String>, Vec<[i32; 4]>)>,
}

/// What a player reads only as it starts (`07` P3.5): the power-saving
/// card and HDR. A change starts the players again.
fn afresh(s: &settings::Settings) -> (bool, bool) {
    (s.desktop.quality.integrated, s.desktop.quality.hdr)
}

/// One player: what decides about it, and its process.
#[derive(Default)]
struct Slot {
    sup: Supervisor,
    child: Option<std::process::Child>,
    path: String,
    warned: bool,
    /// What the player was last told: paused or not.
    told: Option<bool>,
}

impl Slot {
    fn running(&mut self, dir: &Path) -> bool {
        match self.child.as_mut().map(std::process::Child::try_wait) {
            Some(Ok(None)) => true,
            Some(Ok(Some(status))) => {
                if !status.success() {
                    debug::log_warn(
                        dir,
                        &format!("video background: the player stopped ({status})"),
                    );
                }
                self.child = None;
                false
            }
            Some(Err(_)) => {
                self.child = None;
                false
            }
            None => false,
        }
    }

    fn step(&mut self, dir: &Path, screen: Option<&str>, want: bool) {
        let file_ok = !self.path.is_empty() && Path::new(&self.path).is_file();
        let want_now = want && file_ok;
        if want && !file_ok && !self.warned {
            debug::log_warn(
                dir,
                &format!("video background: {:?} is not there", self.path),
            );
            self.warned = true;
        }
        if !want || file_ok {
            self.warned = false;
        }
        let running = self.running(dir);
        let was_given_up = self.sup.gave_up();
        match self.sup.step(want_now, &self.path, running, Instant::now()) {
            Action::Start => match player_path() {
                Some(exe) if exe.is_file() => {
                    let mut cmd = std::process::Command::new(exe);
                    cmd.env("TZT_RIG_PARENT_PID", std::process::id().to_string())
                        .stdin(std::process::Stdio::piped())
                        .arg("--path")
                        .arg(&self.path);
                    if let Some(id) = screen {
                        cmd.arg("--monitor").arg(id);
                    }
                    match cmd.spawn() {
                        Ok(c) => {
                            self.child = Some(c);
                            self.told = None;
                        }
                        Err(e) => debug::log_error(
                            dir,
                            &format!("video background: couldn't start the player ({e})"),
                        ),
                    }
                }
                _ => debug::log_error(dir, "video background: vanta-video.exe is missing"),
            },
            Action::Stop => self.stop(),
            Action::Nothing => {}
        }
        if self.sup.gave_up() && !was_given_up {
            debug::log_error(
                dir,
                "video background: the player keeps failing; choose another video or turn it off and on",
            );
        }
    }

    /// Tells the player to pause or play, once each time that changes.
    fn tell(&mut self, paused: bool) {
        if self.told == Some(paused) {
            return;
        }
        let Some(input) = self.child.as_mut().and_then(|c| c.stdin.as_mut()) else {
            return;
        };
        let line: &[u8] = if paused { b"pause\n" } else { b"play\n" };
        if input.write_all(line).and_then(|()| input.flush()).is_ok() {
            self.told = Some(paused);
        }
    }

    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn run(dir: &Path, look: impl Fn() -> Look) {
    let mut slots: std::collections::HashMap<Option<String>, Slot> =
        std::collections::HashMap::new();
    // Asleep until the settings change; with a video playing, a look at
    // its player each second as well (it is started again if it ended),
    // and at once when a reason to pause comes or goes.
    let (tx, changed) = std::sync::mpsc::channel();
    let wake = tx.clone();
    // What is asked for is read again when the settings were saved or
    // Windows changed something (a screen that came or went changes where
    // windows may be), and now and then in any case.
    let again_now = Arc::new(AtomicBool::new(false));
    let told = {
        let (tx, again) = (Mutex::new(tx), Arc::clone(&again_now));
        Arc::new(move || {
            again.store(true, Ordering::Release);
            let _ = tx.lock_safe().send(());
        })
    };
    settings::on_change({
        let told = Arc::clone(&told);
        move || told()
    });
    crate::hub::on_news(move |_| told());
    let mut read: Option<(Look, Instant)> = None;
    let mut pauser: Option<crate::video_pause::Pauser> = None;
    let mut why: Option<&'static str> = None;
    let mut started_with: Option<(bool, bool)> = None;
    let mut engine_driver: Option<crate::engine_supervisor::Driver> = None;
    loop {
        if again_now.swap(false, Ordering::AcqRel) {
            read = None;
        }
        let Look {
            videos,
            pause,
            afresh,
            engine,
        } = match read.take_if(|(_, at)| at.elapsed() < READ_AGAIN) {
            Some((look, at)) => {
                read = Some((look.clone(), at));
                look
            }
            None => read.insert((look(), Instant::now())).0.clone(),
        };

        // Players for screens that no longer want one stop; a new video
        // for a screen restarts its player, and so does a new card or HDR
        // choice.
        let again = started_with.is_some_and(|was| was != afresh);
        started_with = Some(afresh);
        if again && !slots.is_empty() {
            debug::log_debug(dir, "video background: started again for its new quality");
        }
        slots.retain(|screen, slot| {
            let keep = !again && videos.iter().any(|(s, p)| s == screen && *p == slot.path);
            if !keep {
                slot.stop();
            }
            keep
        });
        for (screen, path) in &videos {
            let slot = slots.entry(screen.clone()).or_insert_with(|| {
                // What the video is, for the Desktop page's Quality rows.
                crate::video_facts::read_kept(path);
                Slot {
                    path: path.clone(),
                    ..Slot::default()
                }
            });
            slot.step(dir, screen.as_deref(), true);
        }
        let mut gave_up: Vec<String> = slots
            .values()
            .filter(|s| s.sup.gave_up())
            .map(|s| s.path.clone())
            .collect();
        gave_up.sort();
        gave_up.dedup();
        note_failed(gave_up);
        // Why the players should pause, read only while one runs.
        let mut players: Vec<u32> = slots
            .values()
            .filter_map(|s| s.child.as_ref().map(std::process::Child::id))
            .collect();
        // Wallpaper Engine's, while VANTA's wallpapers show in it.
        if let Some(driver) = &engine_driver {
            players.extend(driver.processes());
        }
        let now = if players.is_empty() {
            pauser = None;
            None
        } else {
            pauser
                .get_or_insert_with(|| crate::video_pause::Pauser::new(wake.clone()))
                .reason(&pause, &players)
        };
        if now != why {
            debug::log_debug(
                dir,
                &match now {
                    Some(reason) => format!("video background: paused, {reason}"),
                    None => "video background: playing".to_owned(),
                },
            );
            why = now;
        }
        for slot in slots.values_mut() {
            slot.tell(now.is_some());
        }
        if let Some((mut ask, screens, shown)) = engine {
            // Without a player there, what a player would see itself too.
            ask.paused =
                now.is_some() || crate::video_pause::without_player(&pause, &shown).is_some();
            engine_driver
                .get_or_insert_with(|| crate::engine_supervisor::Driver::new(dir.to_path_buf()))
                .step(&ask, &screens);
        }
        let engine_busy = engine_driver
            .as_ref()
            .is_some_and(crate::engine_supervisor::Driver::busy);
        if slots.is_empty() && !engine_busy {
            let _ = changed.recv();
        } else {
            let _ = changed.recv_timeout(Duration::from_secs(1));
        }
        while changed.try_recv().is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_when_wanted_and_stops_when_not() {
        let mut s = Supervisor::default();
        let t = Instant::now();
        assert_eq!(s.step(true, "a.mp4", false, t), Action::Start);
        assert_eq!(
            s.step(true, "a.mp4", true, t + Duration::from_secs(1)),
            Action::Nothing
        );
        assert_eq!(
            s.step(false, "a.mp4", true, t + Duration::from_secs(2)),
            Action::Stop
        );
        assert_eq!(
            s.step(false, "a.mp4", false, t + Duration::from_secs(3)),
            Action::Nothing
        );
    }

    #[test]
    fn gives_up_on_a_player_that_keeps_failing_until_the_video_changes() {
        let mut s = Supervisor::default();
        let mut t = Instant::now();
        for _ in 0..MAX_FAILS {
            assert_eq!(s.step(true, "bad.mp4", false, t), Action::Start);
            t += Duration::from_secs(1);
        }
        assert_eq!(s.step(true, "bad.mp4", false, t), Action::Nothing);
        assert!(s.gave_up());
        assert_eq!(s.step(true, "good.mp4", false, t), Action::Start);
        assert!(!s.gave_up());
    }

    #[test]
    fn a_player_that_ran_a_while_is_restarted() {
        let mut s = Supervisor::default();
        let mut t = Instant::now();
        for _ in 0..(MAX_FAILS + 2) {
            assert_eq!(s.step(true, "a.mp4", false, t), Action::Start);
            t += Duration::from_secs(60);
        }
    }
}
