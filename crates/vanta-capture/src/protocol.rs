//! What the app and the capture process say to each other: one line each,
//! the app's commands on the capture's standard input, the capture's
//! events on its standard output.

use crate::check::Checked;
use crate::codec::{Able, Codec, Video, SOUND};
use crate::film::Form;
use crate::listen::Listen;
use crate::names::Naming;
use crate::over::Over;
use crate::proof::Fault;
use crate::shot::Shots;
use crate::sound::Voice;
use crate::source::Source;
use crate::stream::SOUNDS;
use std::path::PathBuf;

/// A command from the app.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Save the last `n` seconds (all of the replay when `None`).
    Save(Option<u32>),
    /// Start a recording, or stop the one running.
    Record,
    /// The recording running is paused, or goes on. The replay is not.
    Hold(bool),
    /// Mark this moment of the recording running: a chapter begins.
    Mark,
    Screenshot,
    /// Capture this from now on, in the same video.
    Source(Source),
    /// Keep what there is and capture nothing more (the game left the
    /// front); ignored while a recording runs.
    Pause,
    /// Capture again after a pause.
    Resume,
    /// How loud this is recorded from now on; 0: not at all.
    Gain(Voice, f32),
    /// Whether to tell how loud everything is ([`Event::Levels`]).
    Meters(bool),
    Quit,
}

impl Command {
    pub fn parse(line: &str) -> Option<Self> {
        let mut parts = line.split_whitespace();
        match parts.next()? {
            "save" => Some(Self::Save(parts.next().and_then(|n| n.parse().ok()))),
            "record" => Some(Self::Record),
            "hold" => Some(Self::Hold(parts.next()? == "1")),
            "mark" => Some(Self::Mark),
            "shot" => Some(Self::Screenshot),
            "source" => parts.next().and_then(Source::parse).map(Self::Source),
            "pause" => Some(Self::Pause),
            "resume" => Some(Self::Resume),
            "gain" => Some(Self::Gain(
                Voice::parse(parts.next()?)?,
                parts.next()?.parse().ok()?,
            )),
            "meters" => Some(Self::Meters(parts.next()? == "1")),
            "quit" => Some(Self::Quit),
            _ => None,
        }
    }

    pub fn line(&self) -> String {
        match self {
            Self::Save(Some(n)) => format!("save {n}"),
            Self::Save(None) => "save".into(),
            Self::Record => "record".into(),
            Self::Hold(on) => format!("hold {}", u8::from(*on)),
            Self::Mark => "mark".into(),
            Self::Screenshot => "shot".into(),
            Self::Source(s) => format!("source {}", s.word()),
            Self::Pause => "pause".into(),
            Self::Resume => "resume".into(),
            Self::Gain(voice, gain) => format!("gain {} {gain}", voice.word()),
            Self::Meters(on) => format!("meters {}", u8::from(*on)),
            Self::Quit => "quit".into(),
        }
    }
}

/// An event from the capture.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Running, and how.
    Ready(Running),
    /// The encoders the graphics card of the main screen has; none: only
    /// the software one. (The answer to `--encoders`, after which the
    /// process ends.)
    Encoders(Vec<Able>),
    /// A webcam there is: Windows' name for it, and what it is called. (One
    /// for each is the answer to [`WEBCAMS`], after which the process ends.)
    Webcam(String, String),
    Saved(PathBuf),
    RecordingStarted(PathBuf),
    /// The recording running is paused now, or goes on.
    Held(bool),
    /// So many moments of it are marked.
    Marked(u32),
    /// This file of it is whole: it was as long as one may be, and the
    /// recording goes on in another.
    RecordingPart(PathBuf),
    RecordingSaved(PathBuf),
    Screenshot(PathBuf),
    /// What a test recording came to. (The answer to [`TEST`], after which
    /// the process ends.)
    Tested(Tested),
    /// A part of a video is in this file. `false`: it begins a little before
    /// the moment asked for, at a key frame.
    Trimmed(bool, PathBuf),
    /// A recording that a crash had cut off is whole now.
    Mended(PathBuf),
    /// The drive of this file or folder is nearly full: a recording ended
    /// for it, or what was asked for was not saved.
    Full(PathBuf),
    /// The drive did not keep up with this recording, which ended for it.
    Slow(PathBuf),
    /// This window was closed, or cannot be captured.
    SourceGone(Source),
    /// The loudest of the PC's sound and of the microphone just now, 0 to 1.
    Levels([f32; 2]),
    /// This is wanted and is not recorded: no microphone, or Windows does
    /// not hand it over. The text says what.
    Missing(Voice, String),
    /// Something that was to be drawn over the video is not: the webcam is
    /// gone, or Windows keeps it. The text says what.
    NotOver(String),
    /// A game's pictures come from inside it now, or no longer (`05` C7).
    Inside(bool),
    /// What was saved to this file is not what it is to be: these faults,
    /// and more of it for who is to find out why, a line for each.
    Wrong(PathBuf, Vec<Fault>, Vec<String>),
    /// Something failed; the text says what.
    Error(String),
}

/// How the capture runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Running {
    pub width: u32,
    pub height: u32,
    /// Frames a second.
    pub fps: u32,
    /// About what the video takes, bits a second.
    pub bitrate: u32,
    /// What it is written in: another codec than the one asked for where
    /// this graphics card has no encoder for that.
    pub codec: Codec,
    pub hdr: bool,
    /// The graphics card has no encoder: the processor does it.
    pub software: bool,
    /// How many sound tracks there are.
    pub tracks: u32,
    /// The replay is kept in memory, not on a drive.
    pub memory: bool,
    /// How much of it is kept: less than asked for when memory is short.
    pub seconds: u32,
}

impl Running {
    fn words(&self) -> String {
        format!(
            "{} {} {} {} {} {} {} {} {} {}",
            self.width,
            self.height,
            self.fps,
            self.bitrate,
            self.codec.word(),
            u8::from(self.hdr),
            u8::from(self.software),
            self.tracks,
            u8::from(self.memory),
            self.seconds
        )
    }

    fn parse(words: &str) -> Option<Self> {
        let mut words = words.split_whitespace();
        let mut n = || words.next()?.parse::<u32>().ok();
        let (width, height, fps, bitrate) = (n()?, n()?, n()?, n()?);
        let codec = Codec::parse(words.next()?)?;
        let mut n = || words.next()?.parse::<u32>().ok();
        Some(Self {
            width,
            height,
            fps,
            bitrate,
            codec,
            hdr: n()? == 1,
            software: n()? == 1,
            tracks: n()?,
            memory: n()? == 1,
            seconds: n()?,
        })
    }
}

/// What a test recording came to ([`TEST`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tested {
    /// How it ran.
    pub made: Running,
    /// Pictures a second, and how many did not come.
    pub video: Checked,
    /// How far the sound was from its picture, milliseconds; nothing: there
    /// was none.
    pub off: Option<f32>,
}

impl Tested {
    fn words(&self) -> String {
        let off = self.off.map_or("-".into(), |ms| format!("{ms:.1}"));
        let (made, video) = (self.made.words(), &self.video);
        format!("{:.2} {} {off} {made}", video.fps, video.missed)
    }

    fn parse(words: &str) -> Option<Self> {
        let mut words = words.splitn(4, ' ');
        let video = Checked {
            fps: words.next()?.parse().ok()?,
            missed: words.next()?.parse().ok()?,
        };
        let off = match words.next()? {
            "-" => None,
            ms => Some(ms.parse().ok()?),
        };
        Some(Self {
            made: Running::parse(words.next()?)?,
            video,
            off,
        })
    }
}

impl Event {
    pub fn line(&self) -> String {
        match self {
            Self::Ready(r) => format!("ready {}", r.words()),
            Self::Encoders(has) => {
                let words: Vec<_> = has.iter().map(|a| a.word()).collect();
                format!("encoders {}", words.join(" ")).trim_end().into()
            }
            // Windows' name has no tab.
            Self::Webcam(link, name) => {
                format!("camera {link}\t{}", name.replace(['\r', '\n'], " "))
            }
            Self::Saved(p) => format!("saved {}", p.display()),
            Self::RecordingStarted(p) => format!("recording {}", p.display()),
            Self::Held(on) => format!("held {}", u8::from(*on)),
            Self::Marked(n) => format!("marked {n}"),
            Self::RecordingPart(p) => format!("part {}", p.display()),
            Self::RecordingSaved(p) => format!("recorded {}", p.display()),
            Self::Screenshot(p) => format!("shot {}", p.display()),
            Self::Tested(t) => format!("tested {}", t.words()),
            Self::Trimmed(exact, p) => format!("cut {} {}", u8::from(*exact), p.display()),
            Self::Mended(p) => format!("mended {}", p.display()),
            Self::Full(p) => format!("full {}", p.display()),
            Self::Slow(p) => format!("slow {}", p.display()),
            Self::SourceGone(s) => format!("gone {}", s.word()),
            Self::Levels([pc, mic]) => format!("levels {pc:.3} {mic:.3}"),
            Self::Missing(voice, why) => {
                format!(
                    "missing {} {}",
                    voice.word(),
                    why.replace(['\r', '\n'], " ")
                )
            }
            Self::NotOver(why) => format!("not-over {}", why.replace(['\r', '\n'], " ")),
            Self::Inside(on) => format!("inside {}", u8::from(*on)),
            // No path has a tab.
            Self::Wrong(p, faults, lines) => {
                let faults: Vec<_> = faults.iter().map(|f| f.word()).collect();
                let lines = lines.iter().map(|l| l.replace(['\r', '\n', '\t'], " "));
                let all: Vec<String> = [p.display().to_string(), faults.join(",")]
                    .into_iter()
                    .chain(lines)
                    .collect();
                format!("wrong {}", all.join("\t"))
            }
            Self::Error(e) => format!("error {}", e.replace('\n', " ")),
        }
    }

    pub fn parse(line: &str) -> Option<Self> {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let path = || PathBuf::from(rest);
        match word {
            "ready" => Running::parse(rest).map(Self::Ready),
            "encoders" => Some(Self::Encoders(
                rest.split_whitespace().filter_map(Able::parse).collect(),
            )),
            "camera" => {
                let (link, name) = rest.split_once('\t')?;
                Some(Self::Webcam(link.into(), name.into()))
            }
            "saved" => Some(Self::Saved(path())),
            "recording" => Some(Self::RecordingStarted(path())),
            "held" => Some(Self::Held(rest == "1")),
            "marked" => rest.parse().ok().map(Self::Marked),
            "part" => Some(Self::RecordingPart(path())),
            "recorded" => Some(Self::RecordingSaved(path())),
            "shot" => Some(Self::Screenshot(path())),
            "tested" => Tested::parse(rest).map(Self::Tested),
            "cut" => {
                let (exact, path) = rest.split_once(' ')?;
                Some(Self::Trimmed(exact != "0", path.into()))
            }
            "mended" => Some(Self::Mended(path())),
            "full" => Some(Self::Full(path())),
            "slow" => Some(Self::Slow(path())),
            "gone" => Source::parse(rest).map(Self::SourceGone),
            "levels" => {
                let (pc, mic) = rest.split_once(' ')?;
                Some(Self::Levels([pc.parse().ok()?, mic.parse().ok()?]))
            }
            "missing" => {
                let (voice, why) = rest.split_once(' ').unwrap_or((rest, ""));
                Some(Self::Missing(Voice::parse(voice)?, why.into()))
            }
            "not-over" => Some(Self::NotOver(rest.to_string())),
            "inside" => Some(Self::Inside(rest == "1")),
            "wrong" => {
                let mut parts = rest.split('\t');
                let path = parts.next()?.into();
                let faults = parts.next()?.split(',').filter_map(Fault::parse).collect();
                Some(Self::Wrong(path, faults, parts.map(Into::into).collect()))
            }
            "error" => Some(Self::Error(rest.to_string())),
            _ => None,
        }
    }
}

/// Where the replay is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keep {
    /// In memory while it fits under the limit, on the drive otherwise.
    #[default]
    Auto,
    /// In memory; a replay too long for the limit is kept shorter.
    Memory,
    /// In the buffer folder.
    Drive,
}

impl Keep {
    pub fn parse(s: &str) -> Self {
        match s {
            "memory" => Self::Memory,
            "drive" | "disk" => Self::Drive,
            _ => Self::Auto,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Memory => "memory",
            Self::Drive => "drive",
        }
    }
}

/// The replay is cut into pieces this long, on the drive and in memory
/// (or as long as from one key frame to the next); the oldest piece goes
/// once the rest covers the replay.
pub const SEGMENT_SECS: u32 = 30;
pub const MEMORY_SEGMENT_SECS: u32 = 4;

/// How many seconds a replay of `seconds` holds at the most: the piece that
/// is on its way out too, and in memory the one before and the newest.
pub fn held(memory: bool, seconds: u32) -> u32 {
    let more = if memory {
        3 * MEMORY_SEGMENT_SECS
    } else {
        SEGMENT_SECS
    };
    seconds.saturating_add(more)
}

/// The shortest replay.
pub const MIN_SECS: u32 = 15;

/// Where a replay of `seconds` goes and how long it can be there: (in
/// memory, seconds). `bytes_per_sec` is what a second of it takes,
/// `memory_mb` the most memory it may use, `folder` whether there is a
/// drive folder to use instead.
pub fn place(
    keep: Keep,
    folder: bool,
    seconds: u32,
    bytes_per_sec: u64,
    memory_mb: u32,
) -> (bool, u32) {
    let limit = u64::from(memory_mb.max(64)) << 20;
    let per = bytes_per_sec.max(1);
    let fits = (limit / per).saturating_sub(u64::from(held(true, 0)));
    let fits = u32::try_from(fits).unwrap_or(u32::MAX).max(MIN_SECS);
    let memory = match keep {
        Keep::Memory => true,
        Keep::Drive => !folder,
        Keep::Auto => !folder || seconds <= fits,
    };
    (memory, if memory { seconds.min(fits) } else { seconds })
}

/// What a second of replay takes, bytes: the video in a game (what is
/// promised to fit must fit a busy picture, see [`crate::codec::busiest`])
/// and the sound tracks.
pub fn bytes_per_sec(video: u32, tracks: u32) -> u64 {
    (u64::from(video) + SOUND * u64::from(tracks)) / 8
}

/// The word on the command line that has the capture finish what a crash
/// cut off, and end.
pub const MEND: &str = "--mend";

/// The word that has it take one screenshot of its source, and end.
pub const SHOT: &str = "--shot";

/// The word that has it name the webcams there are, and end.
pub const WEBCAMS: &str = "--webcams";

/// The word that has it record for [`TEST_SECS`], say what that came to
/// ([`Event::Tested`]), delete it and end.
pub const TEST: &str = "--test";
pub const TEST_SECS: u32 = 10;

/// The word that has it cut a part out of a video, and end ([`Trim`]).
pub const TRIM: &str = "--trim";

/// A part of a video, for a file of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trim {
    pub file: PathBuf,
    /// The new file.
    pub to: PathBuf,
    /// From when until when, 100 ns from its start.
    pub from: i64,
    pub until: i64,
    /// It begins at the very picture, not at the key frame before it: a few
    /// pictures are encoded again.
    pub exact: bool,
}

impl Trim {
    /// The command line for it.
    pub fn args(&self) -> Vec<String> {
        vec![
            TRIM.into(),
            self.file.display().to_string(),
            self.to.display().to_string(),
            self.from.to_string(),
            self.until.to_string(),
            u8::from(self.exact).to_string(),
        ]
    }

    pub fn parse(args: impl IntoIterator<Item = String>) -> Option<Self> {
        let mut rest = args.into_iter().skip_while(|a| a != TRIM).skip(1);
        Some(Self {
            file: rest.next()?.into(),
            to: rest.next()?.into(),
            from: rest.next()?.parse().ok()?,
            until: rest.next()?.parse().ok()?,
            exact: rest.next()? != "0",
        })
    }
}

/// How the capture runs, from its command line.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// What is captured at first.
    pub source: Source,
    pub video: Video,
    /// The replay's length, seconds.
    pub seconds: u32,
    /// What of the PC's sound is recorded; `None`: nothing.
    pub listen: Option<Listen>,
    pub mic: bool,
    /// How loud the PC's sound and the microphone are.
    pub gains: [f32; 2],
    /// The PC's sound and the microphone in tracks of their own too.
    pub apart: bool,
    /// The mouse pointer drawn into the video.
    pub cursor: bool,
    /// The games whose pictures are taken from inside them, by their
    /// programs (`05` C7; nothing without the feature `game-hook`).
    pub enter: Vec<String>,
    /// What else is drawn over it, while a recording runs.
    pub over: Over,
    /// Where clips, recordings and screenshots go, how they are named, and
    /// the kind of file a video is.
    pub folder: PathBuf,
    pub names: Naming,
    pub form: Form,
    /// A recording goes on in another file after so many minutes; 0: never.
    pub split: u32,
    pub shots: Shots,
    /// Where the recordings that are not finished are noted.
    pub open: Option<PathBuf>,
    /// The drive folder for the replay; `None` = there is none (memory).
    pub buffer: Option<PathBuf>,
    /// Memory or the drive folder.
    pub keep: Keep,
    /// The most memory the replay may use, MB.
    pub memory_mb: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            source: Source::default(),
            video: Video::default(),
            seconds: 180,
            listen: Some(Listen::Everything),
            mic: true,
            gains: [1.0; 2],
            apart: true,
            cursor: true,
            enter: Vec::new(),
            over: Over::default(),
            folder: PathBuf::from("."),
            names: Naming::default(),
            form: Form::default(),
            split: 0,
            shots: Shots::default(),
            open: None,
            buffer: None,
            keep: Keep::Auto,
            memory_mb: 512,
        }
    }
}

impl Options {
    /// The sound tracks of the file. With only one of the two recorded
    /// there is nothing to keep apart.
    pub fn tracks(&self) -> &'static [&'static str] {
        match (&self.listen, self.mic) {
            (None, false) => &[],
            (Some(_), true) if self.apart => &SOUNDS,
            _ => &SOUNDS[..1],
        }
    }

    pub fn args(&self) -> Vec<String> {
        let mut a = vec![
            "--source".into(),
            self.source.word(),
            "--seconds".into(),
            self.seconds.to_string(),
            "--listen".into(),
            self.listen.as_ref().map_or("off".into(), Listen::word),
            "--mic".into(),
            u8::from(self.mic).to_string(),
            "--gains".into(),
            format!("{} {}", self.gains[0], self.gains[1]),
            "--apart".into(),
            u8::from(self.apart).to_string(),
            "--cursor".into(),
            u8::from(self.cursor).to_string(),
            "--over".into(),
            self.over.word(),
            "--folder".into(),
            self.folder.display().to_string(),
            "--names".into(),
            self.names.word(),
            "--form".into(),
            self.form.word().into(),
            "--split".into(),
            self.split.to_string(),
            "--shots".into(),
            self.shots.word(),
            "--keep".into(),
            self.keep.name().into(),
            "--memory-mb".into(),
            self.memory_mb.to_string(),
        ];
        if !self.enter.is_empty() {
            // No file's name has one.
            a.push("--enter".into());
            a.push(self.enter.join("|"));
        }
        a.extend(self.video.args());
        for (key, path) in [("--buffer", &self.buffer), ("--open", &self.open)] {
            if let Some(path) = path {
                a.push(key.into());
                a.push(path.display().to_string());
            }
        }
        a
    }

    pub fn parse(args: impl IntoIterator<Item = String>) -> Self {
        let mut o = Self::default();
        let mut it = args.into_iter();
        while let Some(k) = it.next() {
            let Some(v) = it.next() else { break };
            match k.as_str() {
                "--source" => o.source = Source::parse(&v).unwrap_or_default(),
                "--seconds" => o.seconds = v.parse().unwrap_or(180),
                "--listen" => o.listen = Listen::parse(&v),
                "--mic" => o.mic = v != "0",
                "--gains" => {
                    for (gain, word) in o.gains.iter_mut().zip(v.split(' ')) {
                        *gain = word.parse().unwrap_or(1.0);
                    }
                }
                "--apart" => o.apart = v != "0",
                "--cursor" => o.cursor = v != "0",
                "--enter" => o.enter = v.split('|').map(str::to_owned).collect(),
                "--over" => o.over = Over::parse(&v),
                "--folder" => o.folder = PathBuf::from(v),
                "--names" => o.names = Naming::parse(&v),
                "--form" => o.form = Form::parse(&v),
                "--split" => o.split = v.parse().unwrap_or(0),
                "--shots" => o.shots = Shots::parse(&v),
                "--open" => o.open = Some(PathBuf::from(v)),
                "--buffer" => o.buffer = Some(PathBuf::from(v)),
                "--keep" => o.keep = Keep::parse(&v),
                "--memory-mb" => o.memory_mb = v.parse().unwrap_or(512),
                k => {
                    o.video.take(k, &v);
                }
            }
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Rate, MAX_BITRATE};
    use crate::shot::Kind;

    const TESTED: Tested = Tested {
        made: Running {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate: 20_000_000,
            codec: Codec::H264,
            hdr: false,
            software: true,
            tracks: 1,
            memory: true,
            seconds: 15,
        },
        video: Checked {
            fps: 59.75,
            missed: 3,
        },
        off: Some(1.5),
    };

    #[test]
    fn commands_round_trip() {
        for c in [
            Command::Save(None),
            Command::Save(Some(30)),
            Command::Record,
            Command::Hold(true),
            Command::Hold(false),
            Command::Mark,
            Command::Screenshot,
            Command::Source(Source::Window {
                handle: 77,
                inside: true,
            }),
            Command::Pause,
            Command::Resume,
            Command::Gain(Voice::Pc, 0.5),
            Command::Gain(Voice::Mic, 0.0),
            Command::Meters(true),
            Command::Meters(false),
            Command::Quit,
        ] {
            assert_eq!(Command::parse(&c.line()), Some(c));
        }
        assert_eq!(Command::parse("nonsense"), None);
        assert_eq!(Command::parse("source nonsense"), None);
        assert_eq!(Command::parse("gain mic"), None);
        assert_eq!(Command::parse("gain radio 1"), None);
    }

    #[test]
    fn a_part_of_a_video_round_trips() {
        let trim = Trim {
            file: "D:/clips/a b.mp4".into(),
            to: "D:/clips/a b (2).mp4".into(),
            from: 12_345_678,
            until: 98_765_432,
            exact: true,
        };
        assert_eq!(Trim::parse(trim.args()), Some(trim.clone()));
        assert_eq!(Trim::parse(trim.args().into_iter().take(4)), None);
        assert_eq!(Trim::parse(Options::default().args()), None);
    }

    #[test]
    fn events_round_trip() {
        for e in [
            Event::Ready(Running {
                width: 2560,
                height: 1440,
                fps: 60,
                bitrate: 22_000_000,
                codec: Codec::Hevc,
                hdr: true,
                software: false,
                tracks: 3,
                memory: true,
                seconds: 180,
            }),
            Event::Encoders(vec![]),
            Event::Encoders(vec![
                Able {
                    codec: Codec::H264,
                    deep: false,
                },
                Able {
                    codec: Codec::Hevc,
                    deep: true,
                },
            ]),
            Event::Saved(PathBuf::from(r"C:\Videos\VANTA\Sekiro\Sekiro 1.mp4")),
            Event::RecordingStarted(PathBuf::from("a b.mp4")),
            Event::Held(true),
            Event::Held(false),
            Event::Marked(3),
            Event::RecordingPart(PathBuf::from("a b.mp4")),
            Event::RecordingSaved(PathBuf::from("a.mp4")),
            Event::Screenshot(PathBuf::from("a.png")),
            Event::Tested(TESTED),
            Event::Tested(Tested {
                off: None,
                ..TESTED
            }),
            Event::Trimmed(true, PathBuf::from(r"C:\clips\a b (2).mp4")),
            Event::Trimmed(false, PathBuf::from("a.mkv")),
            Event::NotOver("webcam: it is gone".into()),
            Event::Inside(true),
            Event::Inside(false),
            Event::Wrong(
                PathBuf::from(r"C:\clips\a b (2).mp4"),
                vec![Fault::Long, Fault::Black],
                vec!["Length: 590.00 s".into(), "Key frames: 3".into()],
            ),
            Event::Wrong("a.mkv".into(), vec![Fault::Shut], Vec::new()),
            Event::Webcam(r"\\?\made#up one&2".into(), "A camera (2)".into()),
            Event::Mended(PathBuf::from("a b.mkv")),
            Event::Full(PathBuf::from(r"D:\Videos\VANTA")),
            Event::Slow("D:\\Clips\\a.mp4".into()),
            Event::SourceGone(Source::Window {
                handle: 7,
                inside: true,
            }),
            Event::Levels([0.5, 0.125]),
            Event::Missing(Voice::Mic, "Element not found.".into()),
            Event::Error("no encoder".into()),
        ] {
            assert_eq!(Event::parse(&e.line()), Some(e));
        }
        assert_eq!(Event::parse("ready 2560 1440 60"), None);
        assert_eq!(Event::parse("ready 1 2 3 4 vp9 0 0 0 0 5"), None);
    }

    #[test]
    fn options_round_trip() {
        let o = Options {
            source: Source::Screen("DISPLAY2".into()),
            video: Video {
                codec: Codec::Av1,
                rate: Rate::Variable(20_000_000),
                max_height: 1080,
                fps: 120,
                key_secs: 4,
                effort: 0,
                hdr: true,
            },
            seconds: 60,
            listen: Some(Listen::But(vec!["a b.exe".into(), "c.exe".into()])),
            mic: false,
            gains: [0.25, 1.5],
            apart: false,
            cursor: false,
            enter: vec![r"D:\a b\c.exe".into(), "d.exe".into()],
            over: Over::parse("clicks keys webcam tl large circle 1 a b"),
            folder: PathBuf::from(r"C:\Videos\VANTA"),
            names: Naming {
                date_first: true,
                what: false,
                folders: false,
            },
            form: Form::Mkv,
            split: 30,
            shots: Shots {
                kind: Kind::Jpeg,
                hdr: true,
                copy: true,
            },
            open: Some(PathBuf::from(r"C:\Data\being recorded.txt")),
            buffer: Some(PathBuf::from(r"C:\Temp\buf")),
            keep: Keep::Drive,
            memory_mb: 1024,
        };
        assert_eq!(Options::parse(o.args()), o);
        for listen in [None, Some(Listen::Everything), Some(Listen::Game)] {
            let o = Options {
                listen,
                ..o.clone()
            };
            assert_eq!(Options::parse(o.args()), o);
        }
    }

    #[test]
    fn a_replay_goes_to_memory_while_it_fits() {
        // A busy 1440p60 at 20 Mbit/s, and sound.
        let per = bytes_per_sec(19_906_560, 1);
        assert_eq!(per, (19_906_560 + 192_000) / 8);
        assert_eq!(place(Keep::Auto, true, 180, per, 512), (true, 180));
        // Twenty minutes do not fit in 512 MB: the drive.
        assert_eq!(place(Keep::Auto, true, 1200, per, 512), (false, 1200));
        // With no folder, or when memory is asked for, it is kept shorter.
        let (memory, secs) = place(Keep::Auto, false, 1200, per, 512);
        assert!(memory && (180..210).contains(&secs), "{secs}");
        assert_eq!(place(Keep::Memory, true, 1200, per, 512), (true, secs));
        assert_eq!(place(Keep::Drive, true, 60, per, 512), (false, 60));
        // Never more than the limit, the extra piece counted.
        assert!(u64::from(held(true, secs)) * per <= 512 << 20);
        // A limit too small for anything still keeps the shortest replay.
        assert_eq!(place(Keep::Memory, true, 600, 50_000_000, 64).1, MIN_SECS);
    }

    proptest::proptest! {
        /// A replay is never made longer than asked; in memory it stays
        /// under the limit (the extra piece counted) unless it is already
        /// the shortest there is; "drive" with a folder never uses memory,
        /// and with no folder memory is all there is.
        #[test]
        fn a_replay_in_memory_stays_under_its_limit(
            keep in proptest::sample::select(vec![Keep::Auto, Keep::Memory, Keep::Drive]),
            folder in proptest::bool::ANY,
            seconds in 1u32..7200,
            per in 1u64..40_000_000,
            memory_mb in 0u32..16_384,
        ) {
            let (memory, kept) = place(keep, folder, seconds, per, memory_mb);
            proptest::prop_assert!(kept <= seconds);
            let limit = u64::from(memory_mb.max(64)) << 20;
            if memory {
                proptest::prop_assert!(
                    kept <= MIN_SECS || u64::from(held(true, kept)) * per <= limit,
                    "{} s at {} B/s over {} MB", kept, per, memory_mb
                );
            } else {
                proptest::prop_assert_eq!(kept, seconds);
                proptest::prop_assert!(folder);
            }
            match keep {
                Keep::Memory => proptest::prop_assert!(memory),
                Keep::Drive => proptest::prop_assert_eq!(memory, !folder),
                Keep::Auto => {}
            }
        }

        /// What a second takes: the video's bits and 192 kbit a track.
        #[test]
        fn a_second_of_replay_is_its_bits_over_eight(bits in 0u32..=MAX_BITRATE, tracks in 0u32..4) {
            let per = bytes_per_sec(bits, tracks);
            proptest::prop_assert_eq!(per, (u64::from(bits) + 192_000 * u64::from(tracks)) / 8);
        }
    }
}
