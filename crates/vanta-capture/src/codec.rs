//! How the video is encoded (`05` C2): the codec, its size and rate, and how
//! much it may take; the presets that choose them all; and about how much
//! room a minute of it needs.

/// What the video is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PartialOrd, Ord, Hash)]
pub enum Codec {
    /// Plays everywhere.
    #[default]
    H264,
    Hevc,
    Av1,
}

impl Codec {
    pub const ALL: [Self; 3] = [Self::H264, Self::Hevc, Self::Av1];

    pub fn word(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.word() == word)
    }

    /// This one, then the others in order: what is tried where it is asked
    /// for.
    pub fn first(self) -> [Self; 3] {
        let mut all = Self::ALL;
        all.sort_by_key(|c| *c != self);
        all
    }

    /// Its share of what H.264 needs for the same picture.
    fn thrift(self) -> f64 {
        match self {
            Self::H264 => 1.0,
            Self::Hevc => 0.7,
            Self::Av1 => 0.6,
        }
    }
}

/// An encoder the machine has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Able {
    pub codec: Codec,
    /// It takes ten bits a colour, which HDR needs.
    pub deep: bool,
}

impl Able {
    pub fn word(self) -> String {
        format!(
            "{}{}",
            self.codec.word(),
            if self.deep { ":10" } else { "" }
        )
    }

    pub fn parse(word: &str) -> Option<Self> {
        let (name, deep) = match word.split_once(':') {
            Some((name, "10")) => (name, true),
            Some(_) => return None,
            None => (word, false),
        };
        Codec::parse(name).map(|codec| Self { codec, deep })
    }
}

/// The best and the least a constant quality can be, as the codecs count it.
pub const BEST: u8 = 1;
pub const LEAST: u8 = 51;

/// The least and the most the video is encoded at, bits a second.
pub const MIN_BITRATE: u32 = 2_000_000;
pub const MAX_BITRATE: u32 = 300_000_000;

/// What the encoder keeps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    /// The same quality all along, whatever it takes: 1 (best) to 51.
    Quality(u8),
    /// The same number of bits every second.
    Constant(u32),
    /// About this many bits a second, more in busy ones.
    Variable(u32),
}

impl Default for Rate {
    fn default() -> Self {
        Self::Quality(24)
    }
}

impl Rate {
    pub fn word(self) -> String {
        match self {
            Self::Quality(q) => format!("cq:{q}"),
            Self::Constant(b) => format!("cbr:{b}"),
            Self::Variable(b) => format!("vbr:{b}"),
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        let (kind, n) = word.split_once(':')?;
        let n: u32 = n.parse().ok()?;
        let bits = n.clamp(MIN_BITRATE, MAX_BITRATE);
        match kind {
            "cq" => Some(Self::Quality(n.clamp(BEST.into(), LEAST.into()) as u8)),
            "cbr" => Some(Self::Constant(bits)),
            "vbr" => Some(Self::Variable(bits)),
            _ => None,
        }
    }
}

/// The most the encoder may spend in a busy second when it keeps to about
/// this many bits: half as much again.
pub fn peak(mean: u32) -> u32 {
    (u64::from(mean) * 3 / 2).min(u64::from(u32::MAX)) as u32
}

/// What a busy second takes at the most, bits, for a video that takes
/// about this much: a game is a busy picture, so this is what a replay of
/// one needs (measured with a variable rate: a 20 minute clip of a game at
/// a mean of 13.3 Mbit/s came to 21).
pub fn busiest(rate: Rate, about: u32) -> u32 {
    match rate {
        // What `about` says is a game's already.
        Rate::Quality(_) | Rate::Constant(_) => about,
        Rate::Variable(_) => peak(about),
    }
}

/// The frame rates offered; 0 is the screen's own.
pub const RATES: [u32; 4] = [30, 60, 120, 0];
/// The least and the most frames a second.
pub const FPS: (u32, u32) = (15, 240);
/// The heights offered; 0 is the size of what is captured.
pub const HEIGHTS: [u32; 4] = [0, 1440, 1080, 720];

/// How the video is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Video {
    pub codec: Codec,
    pub rate: Rate,
    /// Taller pictures are scaled down to this; 0: none is.
    pub max_height: u32,
    /// Frames a second; 0: as many as the screen shows.
    pub fps: u32,
    /// A key frame at least this often, seconds.
    pub key_secs: u32,
    /// How hard the encoder looks for the smallest way to say a picture:
    /// 0 (the least work) to 100. Past [`EFFORT`] a small graphics card no
    /// longer keeps up, for a file hardly smaller.
    pub effort: u32,
    /// A screen in HDR is recorded in HDR, where the encoder can.
    pub hdr: bool,
}

impl Default for Video {
    fn default() -> Self {
        BALANCED
    }
}

/// The most that is worth it (measured: Quick Sync in HEVC at 1080p makes 96
/// frames a second at 30 and 55 at 35, and the file is no smaller).
pub const EFFORT: u32 = 30;

const BALANCED: Video = Video {
    codec: Codec::H264,
    rate: Rate::Quality(24),
    max_height: 1440,
    fps: 60,
    key_secs: 2,
    effort: EFFORT,
    hdr: false,
};

/// The Capture page's choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Preset {
    /// The least work for the graphics card.
    Performance,
    #[default]
    Balanced,
    Quality,
    /// What the user set.
    Custom,
}

impl Preset {
    pub const ALL: [Self; 4] = [
        Self::Performance,
        Self::Balanced,
        Self::Quality,
        Self::Custom,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Self::Performance => "performance",
            Self::Balanced => "balanced",
            Self::Quality => "quality",
            Self::Custom => "custom",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.word() == word)
    }

    /// What it means on a machine that has these encoders; `None`: what the
    /// user set. HDR is no part of it: it is the user's own to turn on.
    pub fn video(self, has: &[Able]) -> Option<Video> {
        match self {
            Self::Performance => Some(Video {
                rate: Rate::Quality(28),
                max_height: 1080,
                effort: 0,
                ..BALANCED
            }),
            Self::Balanced => Some(BALANCED),
            Self::Quality => Some(Video {
                codec: [Codec::Hevc, Codec::Av1]
                    .into_iter()
                    .find(|c| has.iter().any(|a| a.codec == *c))
                    .unwrap_or_default(),
                rate: Rate::Quality(19),
                max_height: 0,
                ..BALANCED
            }),
            Self::Custom => None,
        }
    }
}

/// The software encoder's limits, height and frames a second: more would
/// take the processor from the game.
pub const SOFTWARE: (u32, u32) = (1080, 30);

impl Video {
    /// What the software encoder makes of it.
    pub fn in_software(self) -> Self {
        let (height, fps) = SOFTWARE;
        Self {
            codec: Codec::H264,
            max_height: if self.max_height == 0 {
                height
            } else {
                self.max_height.min(height)
            },
            fps: if self.fps == 0 {
                fps
            } else {
                self.fps.min(fps)
            },
            hdr: false,
            effort: 0,
            ..self
        }
    }

    /// What becomes of it on a machine that has these encoders (none: only
    /// the software one), of a screen in HDR (`bright`) or not.
    pub fn made_by(self, has: &[Able], bright: bool) -> Self {
        let find = |deep: bool| {
            let mut order = self.codec.first().into_iter();
            order.find(|c| has.iter().any(|a| a.codec == *c && (a.deep || !deep)))
        };
        let hdr = self.hdr && bright;
        if let Some(codec) = hdr.then(|| find(true)).flatten() {
            return Self { codec, ..self };
        }
        match find(false) {
            Some(codec) => Self {
                codec,
                hdr: false,
                ..self
            },
            None => self.in_software(),
        }
    }

    pub fn args(&self) -> Vec<String> {
        [
            ("--codec", self.codec.word().to_owned()),
            ("--rate", self.rate.word()),
            ("--max-height", self.max_height.to_string()),
            ("--fps", self.fps.to_string()),
            ("--key", self.key_secs.to_string()),
            ("--effort", self.effort.to_string()),
            ("--hdr", u8::from(self.hdr).to_string()),
        ]
        .into_iter()
        .flat_map(|(k, v)| [k.to_owned(), v])
        .collect()
    }

    /// Takes one of [`Video::args`]. False when it is none of them. A value
    /// that cannot be read leaves what there was.
    pub fn take(&mut self, key: &str, value: &str) -> bool {
        let n = value.parse::<u32>().ok();
        match key {
            "--codec" => self.codec = Codec::parse(value).unwrap_or(self.codec),
            "--rate" => self.rate = Rate::parse(value).unwrap_or(self.rate),
            "--max-height" => self.max_height = n.unwrap_or(self.max_height),
            "--fps" => {
                self.fps = match n {
                    Some(0) => 0,
                    Some(n) => n.clamp(FPS.0, FPS.1),
                    None => self.fps,
                }
            }
            "--key" => self.key_secs = n.map_or(self.key_secs, |n| n.clamp(1, 10)),
            "--effort" => self.effort = n.map_or(self.effort, |n| n.min(100)),
            "--hdr" => self.hdr = value != "0",
            _ => return false,
        }
        true
    }
}

/// The size the video is encoded at: what is captured, scaled down to
/// `max_height` if taller, both even (the encoders need it).
pub fn output_size(w: u32, h: u32, max_height: u32) -> (u32, u32) {
    let (w, h) = if max_height > 0 && h > max_height {
        let nw = (u64::from(w) * u64::from(max_height) / u64::from(h)) as u32;
        (nw, max_height)
    } else {
        (w, h)
    };
    (w & !1, h & !1)
}

/// Bits a pixel takes in a game, at quality 24 in H.264 and 60 frames a
/// second.
const GAME: f64 = 0.15;

/// About what a second of the video takes in a game, bits.
///
/// A constant quality takes what the picture needs, so this is a guess: six
/// steps better is about twice the bits, whatever the codec, and frames that
/// come faster are more like each other.
pub fn about(codec: Codec, rate: Rate, w: u32, h: u32, fps: u32) -> u32 {
    let Rate::Quality(q) = rate else {
        let (Rate::Constant(b) | Rate::Variable(b)) = rate else {
            return MIN_BITRATE;
        };
        return b;
    };
    let steps = (24.0 - f64::from(q)) / 6.0;
    let frames = 60.0 * (f64::from(fps) / 60.0).powf(0.75);
    let bits = f64::from(w) * f64::from(h) * frames * GAME * steps.exp2() * codec.thrift();
    bits.clamp(f64::from(MIN_BITRATE), f64::from(MAX_BITRATE)) as u32
}

/// A minute of it in megabytes, with this many sound tracks.
pub fn megabytes_a_minute(bits: u32, tracks: u32) -> u32 {
    let bits = u64::from(bits) + SOUND * u64::from(tracks);
    (bits * 60 / 8 / 1_000_000) as u32
}

/// What a sound track takes, bits a second.
pub const SOUND: u64 = 192_000;

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn words_come_back() {
        for c in Codec::ALL {
            assert_eq!(Codec::parse(c.word()), Some(c));
            for deep in [false, true] {
                let able = Able { codec: c, deep };
                assert_eq!(Able::parse(&able.word()), Some(able));
            }
        }
        for p in Preset::ALL {
            assert_eq!(Preset::parse(p.word()), Some(p));
        }
        for bad in ["", "vp9", "hevc:8", "hevc:"] {
            assert_eq!(Able::parse(bad), None, "{bad}");
        }
        for bad in ["", "cq", "cq:", "cq:x", "crf:20"] {
            assert_eq!(Rate::parse(bad), None, "{bad}");
        }
        // Out of bounds, the nearest there is.
        assert_eq!(Rate::parse("cq:0"), Some(Rate::Quality(1)));
        assert_eq!(Rate::parse("cq:900"), Some(Rate::Quality(51)));
        assert_eq!(Rate::parse("cbr:1"), Some(Rate::Constant(MIN_BITRATE)));
    }

    #[test]
    fn the_presets_are_the_plans() {
        let video = |p: Preset, has: &[Able]| p.video(has).unwrap();
        let able = |codec| Able { codec, deep: true };
        let p = video(Preset::Performance, &[]);
        assert_eq!((p.max_height, p.fps, p.rate), (1080, 60, Rate::Quality(28)));
        assert_eq!(p.effort, 0);
        let b = video(Preset::Balanced, &[able(Codec::Hevc)]);
        assert_eq!((b.max_height, b.fps, b.rate), (1440, 60, Rate::Quality(24)));
        assert_eq!(b, Video::default());
        for (has, codec) in [
            (vec![able(Codec::H264)], Codec::H264),
            (vec![able(Codec::H264), able(Codec::Av1)], Codec::Av1),
            (Codec::ALL.map(able).to_vec(), Codec::Hevc),
        ] {
            let q = video(Preset::Quality, &has);
            assert_eq!(
                (q.codec, q.rate, q.max_height),
                (codec, Rate::Quality(19), 0)
            );
        }
        assert_eq!(Preset::Custom.video(&[]), None);
        assert!(Preset::ALL
            .iter()
            .filter_map(|p| p.video(&[]))
            .all(|v| v.key_secs == 2 && !v.hdr));
    }

    #[test]
    fn what_a_machine_makes_of_what_is_asked() {
        let has =
            |list: &[&str]| -> Vec<Able> { list.iter().map(|w| Able::parse(w).unwrap()).collect() };
        let asked = |codec, hdr| Video {
            codec,
            hdr,
            ..Video::default()
        };
        let made = |v: Video, list: &[&str], bright| {
            let m = v.made_by(&has(list), bright);
            (m.codec, m.hdr)
        };
        let intel = ["h264", "hevc:10"];
        assert_eq!(made(asked(Codec::H264, false), &intel, true).0, Codec::H264);
        // Not there: the first that is.
        assert_eq!(made(asked(Codec::Av1, false), &intel, true).0, Codec::H264);
        // HDR needs one with ten bits, whatever was asked, and only of a
        // screen in HDR.
        let h264 = asked(Codec::H264, true);
        assert_eq!(made(h264, &intel, true), (Codec::Hevc, true));
        assert_eq!(made(h264, &intel, false), (Codec::H264, false));
        assert_eq!(made(h264, &["h264", "hevc"], true), (Codec::H264, false));
        let all = ["h264", "hevc:10", "av1:10"];
        let av1 = asked(Codec::Av1, true);
        assert_eq!(made(av1, &all, true), (Codec::Av1, true));
        // None: the processor's limits.
        let none = Video::default().made_by(&[], true);
        assert_eq!(none, Video::default().in_software());
    }

    #[test]
    fn software_never_does_more_than_1080_at_30() {
        for max_height in HEIGHTS {
            for fps in RATES {
                let v = Video {
                    codec: Codec::Hevc,
                    max_height,
                    fps,
                    hdr: true,
                    ..Video::default()
                }
                .in_software();
                assert_eq!((v.codec, v.hdr, v.fps), (Codec::H264, false, 30));
                assert_eq!(v.max_height, if max_height == 720 { 720 } else { 1080 });
            }
        }
    }

    #[test]
    fn a_minute_of_the_default_is_about_what_a_game_takes() {
        let v = Video::default();
        let bits = about(v.codec, v.rate, 2560, 1440, v.fps);
        assert_eq!(bits, 33_177_600);
        assert_eq!(megabytes_a_minute(bits, 0), 248);
        assert_eq!(megabytes_a_minute(bits, 3), 253);
        // Six steps better: twice.
        let better = about(v.codec, Rate::Quality(18), 2560, 1440, v.fps);
        assert_eq!(better, bits * 2);
        // What was asked for is what it is.
        let asked = about(Codec::Av1, Rate::Constant(12_000_000), 2560, 1440, 60);
        assert_eq!(asked, 12_000_000);
    }

    #[test]
    fn sizes_are_even_and_scaled() {
        assert_eq!(output_size(2560, 1440, 0), (2560, 1440));
        assert_eq!(output_size(2560, 1440, 1080), (1920, 1080));
        assert_eq!(output_size(1365, 767, 0), (1364, 766));
    }

    fn any_video() -> impl Strategy<Value = Video> {
        (
            prop::sample::select(Codec::ALL.to_vec()),
            prop_oneof![
                (BEST..=LEAST).prop_map(Rate::Quality),
                (MIN_BITRATE..=MAX_BITRATE).prop_map(Rate::Constant),
                (MIN_BITRATE..=MAX_BITRATE).prop_map(Rate::Variable),
            ],
            0u32..5000,
            prop_oneof![Just(0u32), FPS.0..=FPS.1],
            1u32..=10,
            0u32..=100,
            any::<bool>(),
        )
            .prop_map(
                |(codec, rate, max_height, fps, key_secs, effort, hdr)| Video {
                    codec,
                    rate,
                    max_height,
                    fps,
                    key_secs,
                    effort,
                    hdr,
                },
            )
    }

    proptest! {
        #[test]
        fn what_is_asked_for_arrives(v in any_video()) {
            let mut got = Video::default();
            for pair in v.args().chunks(2) {
                prop_assert!(got.take(&pair[0], &pair[1]));
            }
            prop_assert_eq!(got, v);
        }

        #[test]
        fn nonsense_leaves_what_there_was(key in "--[a-z-]{1,12}", value in ".{0,12}") {
            let mut v = Video::default();
            v.take(&key, &value);
            prop_assert!((1..=10).contains(&v.key_secs) && v.effort <= 100);
            prop_assert!(v.fps == 0 || (FPS.0..=FPS.1).contains(&v.fps));
        }

        /// The encoded size is even both ways, never larger than what is
        /// captured, no taller than the limit, and keeps its shape.
        #[test]
        fn the_encoded_size_is_even_within_the_limit_and_the_same_shape(
            w in 16u32..8000,
            h in 16u32..5000,
            max_height in prop_oneof![Just(0u32), 144u32..4400],
        ) {
            let (ow, oh) = output_size(w, h, max_height);
            prop_assert!(ow % 2 == 0 && oh % 2 == 0);
            prop_assert!(ow <= w && oh <= h);
            if max_height == 0 || h <= max_height {
                prop_assert_eq!((ow, oh), (w & !1, h & !1));
            } else {
                prop_assert_eq!(oh, max_height & !1);
                // Same shape, to within the two pixels evenness may take.
                let exact = u64::from(w) * u64::from(max_height) / u64::from(h);
                prop_assert!(exact - u64::from(ow) <= 1, "{} for {}", ow, exact);
            }
        }

        /// A larger picture, more frames or a better quality never takes
        /// less, and what is said is always within the bounds.
        #[test]
        fn what_it_takes_never_falls_as_the_video_grows(
            codec in prop::sample::select(Codec::ALL.to_vec()),
            q in 2u8..=51,
            w in 2u32..8000,
            h in 2u32..5000,
            fps in 15u32..240,
            more in 0u32..2000,
        ) {
            let rate = Rate::Quality(q);
            let b = about(codec, rate, w, h, fps);
            prop_assert!((MIN_BITRATE..=MAX_BITRATE).contains(&b));
            prop_assert!(about(codec, rate, w + more, h, fps) >= b);
            prop_assert!(about(codec, rate, w, h + more, fps) >= b);
            prop_assert!(about(codec, rate, w, h, fps + more) >= b);
            prop_assert!(about(codec, Rate::Quality(q - 1), w, h, fps) >= b);
            prop_assert!(about(Codec::H264, rate, w, h, fps) >= b);
        }
    }
}
