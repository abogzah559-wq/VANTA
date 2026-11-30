//! What the app and the capture process say to each other: one line each,
//! the app's commands on the capture's standard input, the capture's
//! events on its standard output.

use std::path::PathBuf;

/// A command from the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Save the last `n` seconds (all of the replay when `None`).
    Save(Option<u32>),
    /// Start a recording, or stop the one running.
    Record,
    Screenshot,
    Quit,
}

impl Command {
    pub fn parse(line: &str) -> Option<Self> {
        let mut parts = line.split_whitespace();
        match parts.next()? {
            "save" => Some(Self::Save(parts.next().and_then(|n| n.parse().ok()))),
            "record" => Some(Self::Record),
            "shot" => Some(Self::Screenshot),
            "quit" => Some(Self::Quit),
            _ => None,
        }
    }

    pub fn line(&self) -> String {
        match self {
            Self::Save(Some(n)) => format!("save {n}"),
            Self::Save(None) => "save".into(),
            Self::Record => "record".into(),
            Self::Screenshot => "shot".into(),
            Self::Quit => "quit".into(),
        }
    }
}

/// An event from the capture.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Running: the video's size and bitrate, and whether sound is on.
    Ready {
        width: u32,
        height: u32,
        bitrate: u32,
        sound: bool,
    },
    Saved(PathBuf),
    RecordingStarted(PathBuf),
    RecordingSaved(PathBuf),
    Screenshot(PathBuf),
    /// Something failed; the text says what.
    Error(String),
}

impl Event {
    pub fn line(&self) -> String {
        match self {
            Self::Ready {
                width,
                height,
                bitrate,
                sound,
            } => format!("ready {width} {height} {bitrate} {}", u8::from(*sound)),
            Self::Saved(p) => format!("saved {}", p.display()),
            Self::RecordingStarted(p) => format!("recording {}", p.display()),
            Self::RecordingSaved(p) => format!("recorded {}", p.display()),
            Self::Screenshot(p) => format!("shot {}", p.display()),
            Self::Error(e) => format!("error {}", e.replace('\n', " ")),
        }
    }

    pub fn parse(line: &str) -> Option<Self> {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let path = || PathBuf::from(rest);
        match word {
            "ready" => {
                let n: Vec<u32> = rest
                    .split_whitespace()
                    .filter_map(|v| v.parse().ok())
                    .collect();
                (n.len() == 4).then(|| Self::Ready {
                    width: n[0],
                    height: n[1],
                    bitrate: n[2],
                    sound: n[3] == 1,
                })
            }
            "saved" => Some(Self::Saved(path())),
            "recording" => Some(Self::RecordingStarted(path())),
            "recorded" => Some(Self::RecordingSaved(path())),
            "shot" => Some(Self::Screenshot(path())),
            "error" => Some(Self::Error(rest.to_string())),
            _ => None,
        }
    }
}

/// How the capture runs, from its command line.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub monitor: usize,
    pub fps: u32,
    /// The replay's length, seconds.
    pub seconds: u32,
    /// Bits per pixel per frame.
    pub quality: f64,
    pub max_height: u32,
    pub sound: bool,
    /// The microphone mixed in at this gain (0 = off).
    pub mic: f32,
    /// The mouse pointer drawn into the video.
    pub cursor: bool,
    /// Where clips, recordings and screenshots go.
    pub folder: PathBuf,
    /// Where the replay is kept; `None` = in memory.
    pub buffer: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            monitor: 0,
            fps: 60,
            seconds: 300,
            quality: 0.1,
            max_height: 0,
            sound: true,
            mic: 1.0,
            cursor: true,
            folder: PathBuf::from("."),
            buffer: None,
        }
    }
}

impl Options {
    pub fn args(&self) -> Vec<String> {
        let mut a = vec![
            "--monitor".into(),
            self.monitor.to_string(),
            "--fps".into(),
            self.fps.to_string(),
            "--seconds".into(),
            self.seconds.to_string(),
            "--quality".into(),
            self.quality.to_string(),
            "--max-height".into(),
            self.max_height.to_string(),
            "--sound".into(),
            u8::from(self.sound).to_string(),
            "--mic".into(),
            self.mic.to_string(),
            "--cursor".into(),
            u8::from(self.cursor).to_string(),
            "--folder".into(),
            self.folder.display().to_string(),
        ];
        if let Some(b) = &self.buffer {
            a.push("--buffer".into());
            a.push(b.display().to_string());
        }
        a
    }

    pub fn parse(args: impl IntoIterator<Item = String>) -> Self {
        let mut o = Self::default();
        let mut it = args.into_iter();
        while let Some(k) = it.next() {
            let Some(v) = it.next() else { break };
            match k.as_str() {
                "--monitor" => o.monitor = v.parse().unwrap_or(0),
                "--fps" => o.fps = v.parse().unwrap_or(60),
                "--seconds" => o.seconds = v.parse().unwrap_or(300),
                "--quality" => o.quality = v.parse().unwrap_or(0.1),
                "--max-height" => o.max_height = v.parse().unwrap_or(0),
                "--sound" => o.sound = v != "0",
                "--mic" => o.mic = v.parse().unwrap_or(1.0),
                "--cursor" => o.cursor = v != "0",
                "--folder" => o.folder = PathBuf::from(v),
                "--buffer" => o.buffer = Some(PathBuf::from(v)),
                _ => {}
            }
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip() {
        for c in [
            Command::Save(None),
            Command::Save(Some(30)),
            Command::Record,
            Command::Screenshot,
            Command::Quit,
        ] {
            assert_eq!(Command::parse(&c.line()), Some(c));
        }
        assert_eq!(Command::parse("nonsense"), None);
    }

    #[test]
    fn events_round_trip() {
        for e in [
            Event::Ready {
                width: 2560,
                height: 1440,
                bitrate: 22_000_000,
                sound: true,
            },
            Event::Saved(PathBuf::from(r"C:\Videos\3zT Rig\Sekiro\Sekiro 1.mp4")),
            Event::RecordingStarted(PathBuf::from("a b.mp4")),
            Event::RecordingSaved(PathBuf::from("a.mp4")),
            Event::Screenshot(PathBuf::from("a.png")),
            Event::Error("no encoder".into()),
        ] {
            assert_eq!(Event::parse(&e.line()), Some(e));
        }
    }

    #[test]
    fn options_round_trip() {
        let o = Options {
            monitor: 1,
            fps: 120,
            seconds: 60,
            quality: 0.15,
            max_height: 1080,
            sound: false,
            mic: 0.5,
            cursor: false,
            folder: PathBuf::from(r"C:\Videos\3zT Rig"),
            buffer: Some(PathBuf::from(r"C:\Temp\buf")),
        };
        assert_eq!(Options::parse(o.args()), o);
    }
}
