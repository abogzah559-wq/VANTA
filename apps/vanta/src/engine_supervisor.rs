//! Wallpaper Engine's part of the Desktop page's choice (`07` P3.3): its
//! scene, web and application wallpapers are opened through its documented
//! command line (`wallpaper64.exe -control …`, `research/wallpaper-engine.md`)
//! on the screens they are chosen for; on a screen where VANTA's own player
//! plays a video wallpaper of its library, its wallpaper is closed; with
//! the smart pause (`07` P3.4) its wallpapers pause and play. Wallpaper
//! Engine's own wallpapers from before are kept (`<data>\wallpaper-engine-before.json`)
//! and put back when VANTA lets go. VANTA starts Wallpaper Engine when one
//! of its wallpapers is chosen and it is not running; nothing is sent while
//! nothing of VANTA's asks for it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vanta_core::debug;
use vanta_core::wallpaper_engine::{self, Config, Install, Playback, WeCommand, WeSlot};

/// What VANTA asks of Wallpaper Engine: the wallpapers to open
/// (`(screen, project.json)`, `None` = every screen), the screens where
/// VANTA plays a video (theirs closed), and whether to pause.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ask {
    pub shows: Vec<(Option<String>, String)>,
    pub closes: Vec<Option<String>>,
    pub paused: bool,
}

impl Ask {
    /// Whether VANTA asks anything of it.
    pub fn any(&self) -> bool {
        !self.shows.is_empty() || !self.closes.is_empty()
    }
}

/// The commands that bring Wallpaper Engine to `ask` on `screens`
/// (Windows' ids, `config` mapping them to its numbers), and its own
/// wallpapers from now on: kept as they were before the first ask, put
/// back (and every other screen VANTA opened closed) when nothing is asked.
pub fn plan(
    ask: &Ask,
    screens: &[String],
    config: &Config,
    before: Option<&[WeSlot]>,
) -> (Vec<WeCommand>, Option<Vec<WeSlot>>) {
    let on = |screen: &Option<String>| -> Vec<u32> {
        let ids: Vec<&str> = match screen {
            Some(id) => vec![id.as_str()],
            None => screens.iter().map(String::as_str).collect(),
        };
        ids.into_iter()
            .filter_map(|id| config.monitor_of(id))
            .collect()
    };
    if ask.any() {
        let kept = before
            .map(<[WeSlot]>::to_vec)
            .or_else(|| (!config.selected.is_empty()).then(|| config.selected.clone()));
        let mut commands = vec![WeCommand::Play];
        for (screen, file) in &ask.shows {
            commands.extend(on(screen).into_iter().map(|monitor| WeCommand::Open {
                monitor,
                file: file.clone(),
            }));
        }
        for screen in &ask.closes {
            commands.extend(on(screen).into_iter().map(|m| WeCommand::Close(Some(m))));
        }
        if ask.paused {
            commands.push(WeCommand::Pause);
        }
        return (commands, kept);
    }
    let Some(own) = before else {
        return (Vec::new(), None);
    };
    let mut commands = vec![WeCommand::Play];
    commands.extend(own.iter().map(|s| WeCommand::Open {
        monitor: s.monitor,
        file: s.file.clone(),
    }));
    commands.extend(
        config
            .selected
            .iter()
            .filter(|s| !own.iter().any(|o| o.monitor == s.monitor))
            .map(|s| WeCommand::Close(Some(s.monitor))),
    );
    (commands, None)
}

/// Follows what is asked, one look at a time (the video supervisor's).
pub struct Driver {
    dir: PathBuf,
    install: Option<Install>,
    running: bool,
    checked: Option<Instant>,
    /// What VANTA started Wallpaper Engine for.
    launched: Option<Vec<(Option<String>, String)>>,
    playback: Option<Playback>,
    /// What was asked last, and what Wallpaper Engine was last brought to.
    last: Option<Ask>,
    asked: Option<Ask>,
    before: Option<Vec<WeSlot>>,
    /// The worker that sends the commands, in order (each waits for
    /// Wallpaper Engine to take it).
    tx: Option<std::sync::mpsc::Sender<(Install, Vec<WeCommand>)>>,
    /// Tests: this install, running or not, in place of this PC's.
    given: Option<(Install, bool)>,
}

/// Where Wallpaper Engine's own wallpapers are kept while VANTA's show.
fn before_file(dir: &Path) -> PathBuf {
    dir.join("wallpaper-engine-before.json")
}

impl Driver {
    pub fn new(dir: PathBuf) -> Self {
        let before = std::fs::read_to_string(before_file(&dir))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        Self {
            dir,
            install: None,
            running: false,
            checked: None,
            launched: None,
            playback: None,
            last: None,
            asked: None,
            before,
            tx: None,
            given: None,
        }
    }

    /// Tests: `install` in place of this PC's Wallpaper Engine, running
    /// or not.
    pub fn given(dir: PathBuf, install: Install, running: bool) -> Self {
        Self {
            given: Some((install, running)),
            ..Self::new(dir)
        }
    }

    /// Whether it should be looked at again within a second: Wallpaper
    /// Engine is being waited for, or VANTA's wallpapers show in it.
    pub fn busy(&self) -> bool {
        self.launched.is_some() && !self.running || self.asked.as_ref().is_some_and(Ask::any)
    }

    /// Wallpaper Engine's processes while VANTA's wallpapers show in it:
    /// the smart pause leaves their share out.
    pub fn processes(&self) -> Vec<u32> {
        if self.running && self.asked.as_ref().is_some_and(|a| !a.shows.is_empty()) {
            wallpaper_engine::processes()
        } else {
            Vec::new()
        }
    }

    pub fn step(&mut self, ask: &Ask, screens: &[String]) {
        if !ask.any() && self.before.is_none() && self.asked.as_ref().is_none_or(|a| !a.any()) {
            return;
        }
        let changed = self.last.as_ref() != Some(ask);
        self.last = Some(ask.clone());
        if changed
            || self
                .checked
                .is_none_or(|t| t.elapsed() > Duration::from_secs(5))
        {
            self.checked = Some(Instant::now());
            let (install, running) = match &self.given {
                Some((install, running)) => (Some(install.clone()), *running),
                None => {
                    let install = wallpaper_engine::find();
                    let running = install.is_some() && wallpaper_engine::is_running();
                    (install, running)
                }
            };
            self.install = install;
            if running && !self.running {
                // Started (again): what it shows is read afresh.
                self.playback = None;
                self.asked = None;
            }
            self.running = running;
        }
        let Some(install) = self.install.clone() else {
            return;
        };
        if !self.running {
            if !ask.shows.is_empty() && self.launched.as_ref() != Some(&ask.shows) {
                self.launched = Some(ask.shows.clone());
                match install.launch() {
                    Ok(()) => debug::append_debug_log(&self.dir, "wallpaper engine: starting it"),
                    Err(e) => debug::log_warn(
                        &self.dir,
                        &format!("wallpaper engine: couldn't start it — {e}"),
                    ),
                }
            }
            return;
        }
        if self.asked.as_ref() == Some(ask) {
            return;
        }
        let config = install.config().unwrap_or_default();
        // Only the pause changed: nothing is opened again.
        let only_pause = self
            .asked
            .as_ref()
            .is_some_and(|a| a.shows == ask.shows && a.closes == ask.closes);
        let (commands, before) = if only_pause {
            let c = if ask.paused {
                WeCommand::Pause
            } else {
                WeCommand::Play
            };
            (vec![c], self.before.clone())
        } else {
            plan(ask, screens, &config, self.before.as_deref())
        };
        if before != self.before {
            let path = before_file(&self.dir);
            let saved = match &before {
                Some(b) => serde_json::to_string(b)
                    .map_err(|e| e.to_string())
                    .and_then(|t| std::fs::write(&path, t).map_err(|e| e.to_string())),
                None => std::fs::remove_file(&path).or_else(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        Ok(())
                    } else {
                        Err(e.to_string())
                    }
                }),
            };
            if let Err(e) = saved {
                debug::log_warn(&self.dir, &format!("wallpaper engine: {e}"));
            }
            self.before = before;
        }
        // A wallpaper that is gone (unsubscribed) is not sent.
        let present: Vec<WeCommand> = commands
            .into_iter()
            .filter(|c| !matches!(c, WeCommand::Open { file, .. } if !Path::new(file).is_file()))
            .collect();
        let commands = wallpaper_engine::prune(present, &config.selected, self.playback);
        for c in &commands {
            self.playback = Some(self.playback.unwrap_or(Playback::Playing).after(c));
        }
        self.asked = Some(ask.clone());
        if commands.is_empty() {
            return;
        }
        if self.tx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel::<(Install, Vec<WeCommand>)>();
            let dir = self.dir.clone();
            let started = std::thread::Builder::new()
                .name("wallpaper-engine".into())
                .spawn(move || {
                    while let Ok((install, commands)) = rx.recv() {
                        for c in &commands {
                            let what = c.args()[1..].join(" ");
                            match install.send(c) {
                                Ok(()) => {
                                    debug::log_debug(&dir, &format!("wallpaper engine: {what}"));
                                }
                                Err(e) => debug::log_warn(
                                    &dir,
                                    &format!("wallpaper engine: '{what}' failed — {e}"),
                                ),
                            }
                        }
                    }
                });
            match started {
                Ok(_) => self.tx = Some(tx),
                Err(e) => debug::log_warn(&self.dir, &format!("wallpaper engine: {e}")),
            }
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send((install, commands));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(selected: &[(u32, &str)]) -> Config {
        Config {
            monitors: vec![("one".into(), 0), ("two".into(), 1)],
            selected: selected
                .iter()
                .map(|(monitor, file)| WeSlot {
                    monitor: *monitor,
                    file: (*file).into(),
                })
                .collect(),
        }
    }

    fn open(monitor: u32, file: &str) -> WeCommand {
        WeCommand::Open {
            monitor,
            file: file.into(),
        }
    }

    #[test]
    fn its_wallpapers_open_where_chosen_and_its_own_come_back_after() {
        let screens = ["one".to_owned(), "two".to_owned()];
        let own = config(&[(0, "own")]);
        // On every screen: opened on both; its own kept.
        let ask = Ask {
            shows: vec![(None, "city".into())],
            ..Ask::default()
        };
        let (commands, before) = plan(&ask, &screens, &own, None);
        assert_eq!(
            commands,
            [WeCommand::Play, open(0, "city"), open(1, "city")]
        );
        assert_eq!(before.as_deref(), Some(&own.selected[..]));
        // One each: a scene on two, VANTA's video on one (its own closed
        // there), paused; what was kept stays kept.
        let ask = Ask {
            shows: vec![(Some("two".into()), "city".into())],
            closes: vec![Some("one".into())],
            paused: true,
        };
        let now = config(&[(0, "city"), (1, "city")]);
        let (commands, kept) = plan(&ask, &screens, &now, before.as_deref());
        assert_eq!(
            commands,
            [
                WeCommand::Play,
                open(1, "city"),
                WeCommand::Close(Some(0)),
                WeCommand::Pause
            ]
        );
        assert_eq!(kept, before);
        // A screen it does not know is left alone.
        let ask = Ask {
            shows: vec![(Some("three".into()), "city".into())],
            ..Ask::default()
        };
        assert_eq!(
            plan(&ask, &screens, &now, before.as_deref()).0,
            [WeCommand::Play]
        );
        // Let go: its own back where it was, closed where it had none.
        let (commands, kept) = plan(&Ask::default(), &screens, &now, before.as_deref());
        assert_eq!(
            commands,
            [WeCommand::Play, open(0, "own"), WeCommand::Close(Some(1))]
        );
        assert_eq!(kept, None);
        // Nothing asked and nothing kept: nothing sent.
        assert_eq!(
            plan(&Ask::default(), &screens, &now, None),
            (Vec::new(), None)
        );
    }

    /// A stand-in for `wallpaper64.exe` in `dir`: a command file that
    /// writes its arguments to `sent.txt`, its `config.json` beside it.
    fn stand_in(dir: &Path, config: &str) -> Install {
        std::fs::create_dir_all(dir).unwrap();
        let exe = dir.join("wallpaper64.cmd");
        std::fs::write(&exe, "@echo off\r\n>>\"%~dp0sent.txt\" echo(%*\r\n").unwrap();
        std::fs::write(dir.join("config.json"), config).unwrap();
        Install { exe }
    }

    fn sent(dir: &Path, lines: usize) -> Vec<String> {
        let start = Instant::now();
        loop {
            let text = std::fs::read_to_string(dir.join("sent.txt")).unwrap_or_default();
            let got: Vec<String> = text.lines().map(|l| l.trim().to_owned()).collect();
            if got.len() >= lines || start.elapsed() > Duration::from_secs(20) {
                return got;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn the_driver_sends_the_command_line_and_keeps_its_own_wallpapers() {
        let root = std::env::temp_dir().join(format!("vanta-engine-driver-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let we = root.join("we");
        let data = root.join("data");
        std::fs::create_dir_all(&data).unwrap();
        // Two wallpapers: its own before (a scene: config.json names its
        // scene.pkg) and the one chosen in VANTA.
        let item = |name: &str, file: &str| {
            let d = root.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(file), "{}").unwrap();
            d.join(file).display().to_string()
        };
        let own = item("own", "scene.pkg").replace('\\', "/");
        let city = item("city", "project.json");
        let config = |zero: &str, one: Option<&str>| {
            let one = one.map_or(String::new(), |f| {
                format!(r#","Monitor1":{{"file":"{f}"}}"#)
            });
            format!(
                r#"{{"me":{{"general":{{
                "user":{{"monitormap":{{"one":{{"location":0}},"two":{{"location":1}}}}}},
                "wallpaperconfig":{{"selectedwallpapers":{{"Monitor0":{{"file":"{zero}"}}{one}}}}}}}}}}}"#
            )
        };
        let install = stand_in(&we, &config(&own, None));
        let screens = ["one".to_owned(), "two".to_owned()];
        let ask = Ask {
            shows: vec![(None, city.clone())],
            ..Ask::default()
        };

        // Not running: started once, nothing sent.
        let mut d = Driver::given(data.clone(), install.clone(), false);
        d.step(&ask, &screens);
        d.step(&ask, &screens);
        assert_eq!(sent(&we, 1), [""], "started with no arguments, once");
        let _ = std::fs::remove_file(we.join("sent.txt"));

        // Running: played and opened on both screens; its own kept on disk.
        let mut d = Driver::given(data.clone(), install.clone(), true);
        d.step(&ask, &screens);
        let lines = sent(&we, 3);
        assert_eq!(lines[0], "-control play", "{lines:?}");
        for (line, monitor) in lines[1..].iter().zip(["0", "1"]) {
            assert!(
                line.starts_with("-control openWallpaper -file")
                    && line.contains(&city)
                    && line.ends_with(&format!("-monitor {monitor}")),
                "{line}"
            );
        }
        assert!(data.join("wallpaper-engine-before.json").is_file());
        // The same again: nothing more. Paused: only the pause.
        d.step(&ask, &screens);
        let paused = Ask {
            paused: true,
            ..ask.clone()
        };
        d.step(&paused, &screens);
        assert_eq!(sent(&we, 4)[3], "-control pause");
        // It shows the chosen one on both (as config.json says, the
        // project's scene file); let go (another driver: VANTA started
        // again): its own back where it was, the other screen closed.
        let shown = city.replace("project.json", "scene.pkg").replace('\\', "/");
        std::fs::write(we.join("config.json"), config(&shown, Some(&shown))).unwrap();
        let mut d = Driver::given(data.clone(), install, true);
        d.step(&Ask::default(), &screens);
        let lines = sent(&we, 7);
        assert_eq!(lines[4], "-control play", "{lines:?}");
        // Read from config.json with Windows' backslashes.
        let own = own.replace('/', "\\");
        assert!(
            lines[5].starts_with("-control openWallpaper -file")
                && lines[5].contains(&own)
                && lines[5].ends_with("-monitor 0"),
            "{lines:?}"
        );
        assert_eq!(lines[6], "-control closeWallpaper -monitor 1");
        assert!(!data.join("wallpaper-engine-before.json").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
