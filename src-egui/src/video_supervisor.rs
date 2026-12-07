//! Runs the video background (`vanta-video`) — one player for every
//! screen, or one per screen when each has a video of its own — while the
//! settings ask for it, and keeps picture backgrounds at the quality they
//! ask for.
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

/// Starts the thread. `settings` is the app's live copy.
pub fn start(settings: Arc<Mutex<settings::Settings>>, dir: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("video-background".into())
        .spawn(move || run(&settings, &dir));
}

/// The videos to play: `(screen, video)`, the screen by Windows' monitor id
/// (`None` = every screen). The profile's background picks them, a video
/// for a screen in place of a picture; without one, the Background page's
/// own video, when it is on.
pub fn wanted(s: &settings::Settings) -> Vec<(Option<String>, String)> {
    use tzt_core::desktop_background::is_video;
    if let Some(bg) = &s.desktop_background {
        if bg.screens.is_empty() {
            if is_video(&bg.path) {
                return vec![(None, bg.path.clone())];
            }
        } else {
            let each: Vec<_> = bg
                .screens
                .iter()
                .filter(|p| is_video(&p.path))
                .map(|p| (Some(p.screen.clone()), p.path.clone()))
                .collect();
            if !each.is_empty() {
                return each;
            }
        }
    }
    if s.video_wallpaper_enabled && !s.video_wallpaper_path.is_empty() {
        return vec![(None, s.video_wallpaper_path.clone())];
    }
    Vec::new()
}

/// One player: what decides about it, and its process.
#[derive(Default)]
struct Slot {
    sup: Supervisor,
    child: Option<std::process::Child>,
    path: String,
    warned: bool,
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
                        .arg("--path")
                        .arg(&self.path);
                    if let Some(id) = screen {
                        cmd.arg("--monitor").arg(id);
                    }
                    match cmd.spawn() {
                        Ok(c) => self.child = Some(c),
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

    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn run(settings: &Arc<Mutex<settings::Settings>>, dir: &Path) {
    let mut slots: std::collections::HashMap<Option<String>, Slot> =
        std::collections::HashMap::new();
    let mut quality: Option<bool> = None;
    // Asleep until the settings change; with a video playing, a look at
    // its player each second as well (it is started again if it ended).
    let (tx, changed) = std::sync::mpsc::channel();
    settings::on_change(move || {
        let _ = tx.send(());
    });
    loop {
        let (videos, full_quality, background) = {
            let s = settings.lock_safe();
            (
                wanted(&s),
                // Windows' own setting is changed only while VANTA shows a
                // picture: with the background given back to Windows (the
                // reset does that) the setting goes back too.
                s.wallpaper_full_quality && s.desktop_background.is_some(),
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

        // Players for screens that no longer want one stop; a new video
        // for a screen restarts its player.
        slots.retain(|screen, slot| {
            let keep = videos.iter().any(|(s, p)| s == screen && *p == slot.path);
            if !keep {
                slot.stop();
            }
            keep
        });
        for (screen, path) in &videos {
            let slot = slots.entry(screen.clone()).or_insert_with(|| Slot {
                path: path.clone(),
                ..Slot::default()
            });
            slot.step(dir, screen.as_deref(), true);
        }
        if slots.is_empty() {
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
