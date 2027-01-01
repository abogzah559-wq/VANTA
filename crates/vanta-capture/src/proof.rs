//! Whether a video that was just saved is what it is to be (`05` C5): no
//! longer than was asked for, its pictures one after the other, its first
//! and its last one there to see and not black. Who saved it hears of it
//! then, and not when they want to show it to somebody.
//!
//! What Windows makes of the pictures is [`crate::win::prove`]'s.

use crate::movie::Movie;
use std::io::{Read, Seek};

/// 100 ns units in a second.
const SECOND: f64 = 10_000_000.0;

/// What is wrong with a video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Nothing can be read of the file, or Windows cannot show its first or
    /// its last picture.
    Shut,
    /// It is longer than was asked for.
    Long,
    /// Its pictures do not come one after the other.
    Times,
    /// There is nothing to see in it.
    Black,
}

impl Fault {
    pub const ALL: [Self; 4] = [Self::Shut, Self::Long, Self::Times, Self::Black];

    pub fn word(self) -> &'static str {
        match self {
            Self::Shut => "shut",
            Self::Long => "long",
            Self::Times => "times",
            Self::Black => "black",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.word() == word)
    }
}

/// How one picture looks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Look {
    Seen,
    Black,
    /// Windows does not show it. The text says why.
    Not(String),
}

impl Look {
    /// Of a picture's brightness, line after line; `black`: as bright as
    /// black is, and a little more. A pointer alone, or a word, is nothing
    /// to see.
    pub fn of(mut light: impl ExactSizeIterator<Item = u16>, black: u16) -> Self {
        let most = light.len() / 1000;
        let seen = light.try_fold(0, |n, v| {
            let n = n + usize::from(v > black);
            if n > most {
                Err(())
            } else {
                Ok(n)
            }
        });
        if seen.is_err() {
            Self::Seen
        } else {
            Self::Black
        }
    }

    fn says(&self) -> String {
        match self {
            Self::Seen => "fine".into(),
            Self::Black => "black".into(),
            Self::Not(why) => format!("not shown ({why})"),
        }
    }
}

/// What a video came to.
#[derive(Debug, Clone, Default)]
pub struct Proof {
    /// It cannot be read: why.
    shut: Option<String>,
    /// The longest it may be, 100 ns; none: it may be any.
    most: Option<i64>,
    long: i64,
    pictures: usize,
    keys: usize,
    /// The longest time between two key frames, and two pictures.
    apart: i64,
    hole: i64,
    /// So many pictures are at the same moment as the one before.
    crowded: usize,
    /// The pictures that were looked at: when they are, and how they look.
    pub looks: Vec<(i64, Look)>,
}

impl Proof {
    /// Of a file that cannot be read.
    pub fn shut(why: &str) -> Self {
        Self {
            shut: Some(why.to_owned()),
            ..Self::default()
        }
    }

    /// What the file says of its pictures; `secs`: how long it was to be.
    pub fn of<F: Read + Seek>(movie: &Movie<F>, secs: Option<u32>) -> Self {
        /// No two pictures are so near: the quickest come 4 ms apart. A
        /// Matroska file counts in whole milliseconds.
        const NEAR: i64 = 15_000;
        let long = movie.long();
        let (times, keys) = (movie.pictures_in(0, i64::MAX), movie.keys());
        let most = |t: &[i64], end: i64| {
            let ends = t.iter().skip(1).copied().chain([end]);
            t.iter().zip(ends).map(|(a, b)| b - a).max().unwrap_or(0)
        };
        let apart = most(&keys, long);
        Self {
            shut: None,
            // It begins with the key frame before the moment asked for.
            most: secs.map(|s| i64::from(s) * SECOND as i64 + apart.min(10 * SECOND as i64)),
            long,
            pictures: times.len(),
            keys: keys.len(),
            apart,
            hole: most(&times, long),
            crowded: times.windows(2).filter(|t| t[1] - t[0] < NEAR).count(),
            looks: Vec::new(),
        }
    }

    /// The first or the last picture that was looked at is black: it may be
    /// the moment, so others are to be looked at too.
    pub fn is_dark(&self) -> bool {
        let ends = [self.looks.first(), self.looks.last()];
        ends.into_iter().flatten().any(|(_, l)| *l == Look::Black)
    }

    pub fn faults(&self) -> Vec<Fault> {
        let count = |of: fn(&Look) -> bool| self.looks.iter().filter(|(_, l)| of(l)).count();
        let black = count(|l| *l == Look::Black);
        let has = |fault| match fault {
            Fault::Shut => self.shut.is_some() || count(|l| matches!(l, Look::Not(_))) > 0,
            // The last picture's own time is not counted.
            Fault::Long => self.most.is_some_and(|m| self.long > m + SECOND as i64),
            // One or two are where a recording went on after a pause.
            Fault::Times => self.crowded > 2 && self.crowded * 100 > self.pictures,
            Fault::Black => self.is_dark() && black * 2 > self.looks.len(),
        };
        Fault::ALL.into_iter().filter(|f| has(*f)).collect()
    }

    /// The same for who is to find out why, a line for each.
    pub fn lines(&self) -> Vec<String> {
        let secs = |t: i64| format!("{:.2} s", t as f64 / SECOND);
        if let Some(why) = &self.shut {
            return vec![format!("File: cannot be read ({why})")];
        }
        let most = self.most.map_or("any".into(), secs);
        let mut lines = vec![
            format!("Length: {}, at the most {most}", secs(self.long)),
            format!(
                "Pictures: {}, the longest {}, at the same moment as another {}",
                self.pictures,
                secs(self.hole),
                self.crowded
            ),
            format!(
                "Key frames: {}, up to {} apart",
                self.keys,
                secs(self.apart)
            ),
        ];
        let looks = self.looks.iter();
        lines.extend(looks.map(|(at, l)| format!("Picture at {}: {}", secs(*at), l.says())));
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::Codec;
    use crate::mkv::MkvWriter;
    use crate::mp4::Mp4Writer;
    use crate::stream::{Colour, VideoParams};
    use std::io::Cursor;

    const S: i64 = 10_000_000;

    /// A video whose pictures are at these times, every so many of them a
    /// key frame, as either kind of file.
    fn films(times: &[i64], keys: usize) -> [Movie<Cursor<Vec<u8>>>; 2] {
        let video = VideoParams {
            width: 640,
            height: 360,
            codec: Codec::H264,
            colour: Colour::Sdr,
        };
        let picture = |key: bool| -> Vec<u8> {
            let nal = |body: &[u8]| [&[0, 0, 0, 1][..], body].concat();
            if key {
                [&[0x67, 100, 0, 40][..], &[0x68, 0xEE], &[0x65, 1]]
                    .map(nal)
                    .concat()
            } else {
                nal(&[0x41, 1])
            }
        };
        let mut mp4 = Mp4Writer::new(Cursor::new(Vec::new()), video.clone(), &[]).unwrap();
        let mut mkv = MkvWriter::new(Cursor::new(Vec::new()), video, &[]).unwrap();
        for (i, t) in times.iter().enumerate() {
            let key = i % keys == 0;
            mp4.write_video(*t, key, &picture(key)).unwrap();
            mkv.write_video(*t, key, &picture(key)).unwrap();
        }
        [mp4.finish().unwrap(), mkv.finish().unwrap()].map(|f| Movie::open(f).unwrap())
    }

    fn even(secs: i64) -> Vec<i64> {
        (0..secs * 60).map(|n| n * S / 60).collect()
    }

    #[test]
    fn a_video_that_is_what_it_is_to_be_has_no_fault() {
        for movie in films(&even(31), 120) {
            for secs in [None, Some(30), Some(300)] {
                let mut p = Proof::of(&movie, secs);
                p.looks = vec![(0, Look::Seen), (S, Look::Seen)];
                assert_eq!(p.faults(), [], "{p:?}");
                assert_eq!(p.lines().len(), 5, "{:?}", p.lines());
            }
        }
    }

    #[test]
    fn one_that_is_too_long_is_found_out() {
        // A key frame every five minutes: twice what was asked for.
        for movie in films(&(0..590).map(|n| n * S).collect::<Vec<_>>(), 288) {
            let p = Proof::of(&movie, Some(300));
            assert_eq!(p.faults(), [Fault::Long]);
            let says = p.lines().join("|");
            assert!(
                says.contains("Length: 590.00 s, at the most 310.00 s"),
                "{says}"
            );
            assert!(says.contains("up to 288.00 s apart"), "{says}");
            assert_eq!(Proof::of(&movie, None).faults(), []);
        }
        for movie in films(&even(40), 120) {
            assert_eq!(Proof::of(&movie, Some(30)).faults(), [Fault::Long]);
            assert_eq!(Proof::of(&movie, Some(38)).faults(), []);
        }
    }

    #[test]
    fn pictures_written_over_each_other_are_found_out() {
        // As they come from an encoder that makes some of a later one.
        let order = [0, 3, 1, 2, 6, 4, 5, 9, 7, 8, 12, 10, 11, 15, 13, 14];
        let times: Vec<i64> = order.iter().map(|n| n * S / 60).collect();
        for movie in films(&times, 100) {
            assert!(Proof::of(&movie, None).faults().contains(&Fault::Times));
        }
    }

    #[test]
    fn only_a_video_that_is_black_is_called_so() {
        let [movie, _] = films(&even(10), 120);
        let with = |looks: &[u8]| {
            let mut p = Proof::of(&movie, Some(10));
            let look = |b: &u8| match b {
                b'b' => Look::Black,
                b'n' => Look::Not("no decoder".into()),
                _ => Look::Seen,
            };
            p.looks = (0..).zip(looks.iter().map(look)).collect();
            (p.is_dark(), p.faults())
        };
        assert_eq!(with(b"ss"), (false, vec![]));
        // It begins in a loading screen.
        assert_eq!(with(b"bs"), (true, vec![]));
        assert_eq!(with(b"bbsss"), (true, vec![]));
        assert_eq!(with(b"bbbbb"), (true, vec![Fault::Black]));
        assert_eq!(with(b"sbbbb"), (true, vec![Fault::Black]));
        assert_eq!(with(b"sn"), (false, vec![Fault::Shut]));
        assert_eq!(Proof::shut("no index").faults(), [Fault::Shut]);
    }

    #[test]
    fn a_pointer_on_black_is_still_black() {
        let light = |n: usize| (0..1920 * 1080).map(move |i| if i < n { 235 } else { 16 });
        assert_eq!(Look::of(light(0), 24), Look::Black);
        assert_eq!(Look::of(light(600), 24), Look::Black);
        assert_eq!(Look::of(light(20_000), 24), Look::Seen);
    }

    #[test]
    fn a_fault_keeps_its_name() {
        for f in Fault::ALL {
            assert_eq!(Fault::parse(f.word()), Some(f));
        }
        assert_eq!(Fault::parse("none"), None);
    }
}
