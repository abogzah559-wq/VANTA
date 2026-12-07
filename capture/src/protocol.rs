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
    /// Keep what there is and capture nothing more (the game left the
    /// front); ignored while a recording runs.
    Pause,
    /// Capture again after a pause.
    Resume,
    Quit,
}

impl Command {
    pub fn parse(line: &str) -> Option<Self> {
        let mut parts = line.split_whitespace();
        match parts.next()? {
            "save" => Some(Self::Save(parts.next().and_then(|n| n.parse().ok()))),
            "record" => Some(Self::Record),
            "shot" => Some(Self::Screenshot),
            "pause" => Some(Self::Pause),
            "resume" => Some(Self::Resume),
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
            Self::Pause => "pause".into(),
            Self::Resume => "resume".into(),
            Self::Quit => "quit".into(),
        }
    }
}

/// An event from the capture.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Running: the video's size and bitrate, whether sound is on, whether
    /// the replay is kept in memory (not on a drive), and how many seconds
    /// of it are kept (fewer than asked when memory is short).
    Ready {
        width: u32,
        height: u32,
        bitrate: u32,
        sound: bool,
        memory: bool,
        seconds: u32,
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
                memory,
                seconds,
            } => format!(
                "ready {width} {height} {bitrate} {} {} {seconds}",
                u8::from(*sound),
                u8::from(*memory)
            ),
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
                (n.len() == 6).then(|| Self::Ready {
                    width: n[0],
                    height: n[1],
                    bitrate: n[2],
                    sound: n[3] == 1,
                    memory: n[4] == 1,
                    seconds: n[5],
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

/// The replay is cut into pieces this long; the oldest piece goes once the
/// rest covers the replay, so up to this much more than asked is held.
pub const SEGMENT_SECS: u32 = 30;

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
    let fits = (limit / per).saturating_sub(u64::from(SEGMENT_SECS));
    let fits = u32::try_from(fits).unwrap_or(u32::MAX).max(MIN_SECS);
    let memory = match keep {
        Keep::Memory => true,
        Keep::Drive => !folder,
        Keep::Auto => !folder || seconds <= fits,
    };
    (memory, if memory { seconds.min(fits) } else { seconds })
}

/// The most the encoder may spend in a busy second, for a mean bitrate:
/// half as much again. A game is a busy picture, so this is what a replay
/// of one really takes (measured: a 20 minute clip of a game at a mean of
/// 13.3 Mbit/s came to 21 Mbit/s).
pub fn peak_bitrate(mean: u32) -> u32 {
    (u64::from(mean) * 3 / 2).min(u64::from(u32::MAX)) as u32
}

/// What a second of replay takes, bytes: the video at its peak bitrate
/// (what is promised to fit must fit a busy game) and the sound.
pub fn bytes_per_sec(video_bitrate: u32, sound: bool) -> u64 {
    (u64::from(peak_bitrate(video_bitrate)) + if sound { 160_000 } else { 0 }) / 8
}

/// The size the video is encoded at: the screen's, scaled down to
/// `max_height` if taller, both even (NV12 needs it).
pub fn output_size(w: u32, h: u32, max_height: u32) -> (u32, u32) {
    let (w, h) = if max_height > 0 && h > max_height {
        let nw = (u64::from(w) * u64::from(max_height) / u64::from(h)) as u32;
        (nw, max_height)
    } else {
        (w, h)
    };
    (w & !1, h & !1)
}

/// The bitrate for a size, frame rate and quality (bits per pixel per frame).
pub fn bitrate(w: u32, h: u32, fps: u32, bpp: f64) -> u32 {
    let b = f64::from(w) * f64::from(h) * f64::from(fps) * bpp;
    if b.is_nan() {
        // A quality that is no number (a damaged setting): the least.
        return MIN_BITRATE;
    }
    b.clamp(f64::from(MIN_BITRATE), f64::from(MAX_BITRATE)) as u32
}

/// The least and the most the video is encoded at, bits a second.
pub const MIN_BITRATE: u32 = 2_000_000;
pub const MAX_BITRATE: u32 = 120_000_000;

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
            monitor: 0,
            fps: 60,
            seconds: 180,
            quality: 0.06,
            max_height: 0,
            sound: true,
            mic: 1.0,
            cursor: true,
            folder: PathBuf::from("."),
            buffer: None,
            keep: Keep::Auto,
            memory_mb: 512,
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
            "--keep".into(),
            self.keep.name().into(),
            "--memory-mb".into(),
            self.memory_mb.to_string(),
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
                "--seconds" => o.seconds = v.parse().unwrap_or(180),
                "--quality" => o.quality = v.parse().unwrap_or(0.06),
                "--max-height" => o.max_height = v.parse().unwrap_or(0),
                "--sound" => o.sound = v != "0",
                "--mic" => o.mic = v.parse().unwrap_or(1.0),
                "--cursor" => o.cursor = v != "0",
                "--folder" => o.folder = PathBuf::from(v),
                "--buffer" => o.buffer = Some(PathBuf::from(v)),
                "--keep" => o.keep = Keep::parse(&v),
                "--memory-mb" => o.memory_mb = v.parse().unwrap_or(512),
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
            Command::Pause,
            Command::Resume,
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
                memory: true,
                seconds: 180,
            },
            Event::Saved(PathBuf::from(r"C:\Videos\VANTA\Sekiro\Sekiro 1.mp4")),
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
            folder: PathBuf::from(r"C:\Videos\VANTA"),
            buffer: Some(PathBuf::from(r"C:\Temp\buf")),
            keep: Keep::Drive,
            memory_mb: 1024,
        };
        assert_eq!(Options::parse(o.args()), o);
    }

    #[test]
    fn sizes_are_even_and_scaled() {
        assert_eq!(output_size(2560, 1440, 0), (2560, 1440));
        assert_eq!(output_size(2560, 1440, 1080), (1920, 1080));
        assert_eq!(output_size(1365, 767, 0), (1364, 766));
    }

    #[test]
    fn bitrate_follows_size_and_is_bounded() {
        assert_eq!(bitrate(1920, 1080, 60, 0.1), 12_441_600);
        assert_eq!(bitrate(10, 10, 15, 0.1), 2_000_000);
    }

    #[test]
    fn a_replay_goes_to_memory_while_it_fits() {
        // 1440p60 at the standard quality: 13.3 Mbit/s (20 at its peak)
        // and sound.
        let per = bytes_per_sec(13_271_040, true);
        assert_eq!(per, (19_906_560 + 160_000) / 8);
        assert_eq!(place(Keep::Auto, true, 180, per, 512), (true, 180));
        // Twenty minutes do not fit in 512 MB: the drive.
        assert_eq!(place(Keep::Auto, true, 1200, per, 512), (false, 1200));
        // With no folder, or when memory is asked for, it is kept shorter.
        let (memory, secs) = place(Keep::Auto, false, 1200, per, 512);
        assert!(memory && (150..200).contains(&secs), "{secs}");
        assert_eq!(place(Keep::Memory, true, 1200, per, 512), (true, secs));
        assert_eq!(place(Keep::Drive, true, 60, per, 512), (false, 60));
        // Never more than the limit, the extra piece counted.
        assert!(u64::from(secs + SEGMENT_SECS) * per <= 512 << 20);
        // A limit too small for anything still keeps the shortest replay.
        assert_eq!(place(Keep::Memory, true, 600, 50_000_000, 64).1, MIN_SECS);
    }

    #[test]
    fn a_quality_that_is_no_number_gives_the_least_bitrate_not_none() {
        assert_eq!(bitrate(2560, 1440, 60, f64::NAN), MIN_BITRATE);
        assert_eq!(bitrate(2560, 1440, 60, f64::INFINITY), MAX_BITRATE);
        assert_eq!(bitrate(2560, 1440, 60, -1.0), MIN_BITRATE);
    }

    proptest::proptest! {
        /// The encoded size is even both ways, never larger than the
        /// screen, no taller than the limit, and keeps the screen's shape.
        #[test]
        fn the_encoded_size_is_even_within_the_limit_and_the_same_shape(
            w in 16u32..8000,
            h in 16u32..5000,
            max_height in proptest::prop_oneof![proptest::strategy::Just(0u32), 144u32..4400],
        ) {
            let (ow, oh) = output_size(w, h, max_height);
            proptest::prop_assert!(ow % 2 == 0 && oh % 2 == 0);
            proptest::prop_assert!(ow <= w && oh <= h);
            if max_height == 0 || h <= max_height {
                proptest::prop_assert_eq!((ow, oh), (w & !1, h & !1));
            } else {
                proptest::prop_assert_eq!(oh, max_height & !1);
                // Same shape, to within the two pixels evenness may take.
                let exact = u64::from(w) * u64::from(max_height) / u64::from(h);
                proptest::prop_assert!(exact - u64::from(ow) <= 1, "{} for {}", ow, exact);
            }
        }

        /// The bitrate is always within its bounds, whatever the numbers,
        /// and a larger picture, a higher frame rate or a better quality
        /// never lowers it.
        #[test]
        fn the_bitrate_is_bounded_and_never_falls_as_the_video_grows(
            w in 2u32..8000,
            h in 2u32..5000,
            fps in 1u32..241,
            bpp in proptest::num::f64::ANY,
            more in 0u32..2000,
        ) {
            let b = bitrate(w, h, fps, bpp);
            proptest::prop_assert!((MIN_BITRATE..=MAX_BITRATE).contains(&b), "{}", b);
            if bpp.is_finite() && bpp >= 0.0 {
                proptest::prop_assert!(bitrate(w + more, h, fps, bpp) >= b);
                proptest::prop_assert!(bitrate(w, h + more, fps, bpp) >= b);
                proptest::prop_assert!(bitrate(w, h, fps + more, bpp) >= b);
                proptest::prop_assert!(bitrate(w, h, fps, bpp * 2.0) >= b);
            }
        }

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
                    kept <= MIN_SECS || u64::from(kept + SEGMENT_SECS) * per <= limit,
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

        /// What a second takes: the video's bits at their peak and, with
        /// sound, 160 kbit.
        #[test]
        fn a_second_of_replay_is_its_bits_over_eight(bits in 0u32..=MAX_BITRATE, sound in proptest::bool::ANY) {
            let per = bytes_per_sec(bits, sound);
            proptest::prop_assert_eq!(per, (u64::from(bits) * 3 / 2 + if sound { 160_000 } else { 0 }) / 8);
            proptest::prop_assert!(peak_bitrate(bits) >= bits);
            proptest::prop_assert!(bytes_per_sec(bits, true) >= bytes_per_sec(bits, false));
        }
    }
}
