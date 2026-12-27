//! What a recording came to (`05` C8): how many pictures a second it has,
//! and how many of them did not come. For the test recording on the Capture
//! page, while something moves on the screen all the time: a picture that is
//! not there was lost then, not the same as the one before.

use crate::ring::Kind;

/// 100 ns units in a second.
const SECOND: i64 = 10_000_000;

/// Counts the pictures of a video as they come.
#[derive(Debug)]
pub struct Check {
    fps: u32,
    first: Option<i64>,
    last: i64,
    pictures: u32,
}

/// What they came to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Checked {
    /// Pictures a second.
    pub fps: f32,
    /// How many there would have been, and are not there.
    pub missed: u32,
}

impl Check {
    /// Of a video with `fps` pictures a second.
    pub fn new(fps: u32) -> Self {
        Self {
            fps: fps.max(1),
            first: None,
            last: 0,
            pictures: 0,
        }
    }

    /// A packet that goes into the file; it begins with a key frame.
    pub fn take(&mut self, kind: Kind, time: i64) {
        let Kind::Video { key } = kind else {
            return;
        };
        if self.first.is_none() && !key {
            return;
        }
        self.first.get_or_insert(time);
        self.last = time;
        self.pictures += 1;
    }

    /// Nothing: too few came to say.
    pub fn result(&self) -> Option<Checked> {
        let long = self.last - self.first?;
        if self.pictures < 2 || long <= 0 {
            return None;
        }
        // From the first to the last: a picture less than there are.
        let gaps = self.pictures - 1;
        let room = (long * i64::from(self.fps) + SECOND / 2) / SECOND;
        let room = u32::try_from(room).unwrap_or(u32::MAX);
        Some(Checked {
            fps: (f64::from(gaps) * SECOND as f64 / long as f64) as f32,
            missed: room.saturating_sub(gaps),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: Kind = Kind::Video { key: true };
    const PICTURE: Kind = Kind::Video { key: false };

    fn of(fps: u32, places: impl Iterator<Item = i64>) -> Option<Checked> {
        let mut c = Check::new(fps);
        for (i, n) in places.enumerate() {
            let kind = if i == 0 { KEY } else { PICTURE };
            c.take(kind, 77 + n * SECOND / i64::from(fps));
            c.take(Kind::Sound(0), 77);
        }
        c.result()
    }

    #[test]
    fn a_video_with_every_picture_is_at_its_rate() {
        for fps in [30, 60, 120, 144] {
            let all = of(fps, 0..i64::from(fps) * 10).unwrap();
            assert_eq!(all.missed, 0, "{fps}");
            assert!((all.fps - fps as f32).abs() < 0.01, "{all:?}");
        }
    }

    #[test]
    fn what_did_not_come_is_counted() {
        // Every tenth, and three in a row.
        let some = (0..600).filter(|n| n % 10 != 5 && !(301..304).contains(n));
        let some = of(60, some).unwrap();
        assert_eq!(some.missed, 63);
        assert!((some.fps - 53.7).abs() < 0.05, "{some:?}");
    }

    #[test]
    fn it_begins_with_a_key_frame_and_needs_two_pictures() {
        let mut c = Check::new(60);
        c.take(PICTURE, 0);
        assert_eq!(c.result(), None);
        c.take(KEY, SECOND);
        assert_eq!(c.result(), None);
        c.take(PICTURE, 2 * SECOND);
        let two = c.result().unwrap();
        assert_eq!((two.fps, two.missed), (1.0, 59));
    }
}
