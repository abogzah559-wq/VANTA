//! Runs the video background (`3zt-rig-video`) while the settings ask for
//! it, and keeps picture backgrounds at the quality they ask for.
//!
//! A thread of its own looks at the settings once a second, so this works
//! whether or not any window of the app is drawing. The player is started
//! with this process's id and exits by itself when the app goes away. A
//! player that keeps failing right after it starts — a video Windows can't
//! decode, say — is given up on after a few tries, until the video or the
//! switch changes.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tzt_core::{debug, settings};

use crate::lock_ext::LockSafe;

/// A player that exits within this long of starting failed.
const FAST_FAIL: Duration = Duration::from_secs(5);
/// Fast failures in a row after which it is no longer restarted.
const MAX_FAILS: u32 = 3;

/// The sibling `3zt-rig-video.exe`.
pub fn player_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name("3zt-rig-video.exe"))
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

/// Starts the thread. `settings` is the app's live copy.
pub fn start(settings: Arc<Mutex<settings::Settings>>, dir: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("video-background".into())
        .spawn(move || run(&settings, &dir));
}

fn run(settings: &Arc<Mutex<settings::Settings>>, dir: &Path) {
    let mut sup = Supervisor::default();
    let mut child: Option<std::process::Child> = None;
    let mut quality: Option<bool> = None;
    let mut warned = false;
    loop {
        let (want, path, full_quality, background) = {
            let s = settings.lock_safe();
            (
                s.video_wallpaper_enabled,
                s.video_wallpaper_path.clone(),
                s.wallpaper_full_quality,
                s.desktop_background.clone(),
            )
        };

        if quality != Some(full_quality) {
            if let Err(e) = tzt_core::desktop_background::set_full_quality(full_quality) {
                debug::log_warn(dir, &format!("picture quality: {e}"));
            }
            // A change after start-up: set the picture again so it is
            // re-saved at the new quality.
            if quality.is_some() {
                if let Some(bg) = background {
                    if let Err(e) = tzt_core::desktop_background::show(&bg) {
                        debug::log_warn(dir, &format!("picture quality: {e}"));
                    }
                }
            }
            quality = Some(full_quality);
        }

        let file_ok = !path.is_empty() && Path::new(&path).is_file();
        let want_now = want && file_ok;
        if want && !file_ok && !warned {
            debug::log_warn(dir, &format!("video background: {path:?} is not there"));
            warned = true;
        }
        if !want || file_ok {
            warned = false;
        }
        let running = match child.as_mut().map(std::process::Child::try_wait) {
            Some(Ok(None)) => true,
            Some(Ok(Some(status))) => {
                if !status.success() {
                    debug::log_warn(
                        dir,
                        &format!("video background: the player stopped ({status})"),
                    );
                }
                child = None;
                false
            }
            Some(Err(_)) => {
                child = None;
                false
            }
            None => false,
        };
        let was_given_up = sup.gave_up();
        match sup.step(want_now, &path, running, Instant::now()) {
            Action::Start => match player_path() {
                Some(exe) if exe.is_file() => {
                    match std::process::Command::new(exe)
                        .env("TZT_RIG_PARENT_PID", std::process::id().to_string())
                        .spawn()
                    {
                        Ok(c) => child = Some(c),
                        Err(e) => debug::log_error(
                            dir,
                            &format!("video background: couldn't start the player ({e})"),
                        ),
                    }
                }
                _ => debug::log_error(dir, "video background: 3zt-rig-video.exe is missing"),
            },
            Action::Stop => {
                if let Some(mut c) = child.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
            Action::Nothing => {}
        }
        if sup.gave_up() && !was_given_up {
            debug::log_error(
                dir,
                "video background: the player keeps failing; choose another video or turn it off and on",
            );
        }
        std::thread::sleep(Duration::from_secs(1));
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
