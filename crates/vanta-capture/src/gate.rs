//! A recording that is paused and goes on (`05` C6): which of the packets
//! are in it, and when they are there. The capture goes on meanwhile (the
//! instant replay is not paused with it), so what comes during a pause is
//! left out here and what comes after it is moved up.
//!
//! A video can only go on at a key frame, and a file has its sound without
//! gaps: frame after frame. So after a pause the sound goes on with the
//! frame that is nearest to where the last one ended. However often a
//! recording is paused, its sound is never more than half a frame off.
//! Sound may come before the key frame it belongs to: it waits here for it.

use crate::ring::Kind;
use crate::sound::RATE;
use crate::stream::AAC_FRAME;

/// A frame of sound, 100 ns, rounded: many of them are counted by `long`.
const FRAME: i64 = AAC_FRAME as i64 * 10_000_000 / RATE as i64;

/// So many frames of sound, 100 ns: a third of one is lost in each that is
/// added alone, five milliseconds an hour.
fn long(frames: i64) -> i64 {
    frames * AAC_FRAME as i64 * 10_000_000 / i64::from(RATE)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Now {
    Runs,
    /// Since then.
    Paused(i64),
    /// Paused since the first; goes on at the first key frame from the
    /// second on.
    Goes(i64, i64),
}

#[derive(Debug)]
pub struct Gate {
    now: Now,
    /// The sound since it was told to go on, and the last of the pause's:
    /// track, time, data.
    waits: Vec<(u8, i64, Vec<u8>)>,
    /// The pauses that are over: from when to when.
    cuts: Vec<(i64, i64)>,
    /// Where each track's first frame is, in the file's time, and how many
    /// follow on it.
    runs: Vec<Option<(i64, i64)>>,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            now: Now::Runs,
            waits: Vec::new(),
            cuts: Vec::new(),
            runs: Vec::new(),
        }
    }
}

impl Gate {
    pub fn is_paused(&self) -> bool {
        matches!(self.now, Now::Paused(_))
    }

    /// Nothing from `at` on, until it goes on.
    pub fn pause(&mut self, at: i64) {
        self.now = match self.now {
            Now::Runs => Now::Paused(at),
            // It had not gone on yet.
            Now::Goes(from, _) => Now::Paused(from),
            paused => paused,
        };
    }

    /// Goes on at the next key frame.
    pub fn go_on(&mut self, at: i64) {
        if let Now::Paused(from) = self.now {
            self.now = Now::Goes(from, at);
        }
    }

    /// Hands a packet on to `out`, with the time it has in the file, if it is
    /// in it; and what waited for it.
    pub fn pass(
        &mut self,
        kind: Kind,
        time: i64,
        data: &[u8],
        out: &mut dyn FnMut(Kind, i64, &[u8]),
    ) {
        match kind {
            Kind::Video { key } => {
                if let Now::Goes(from, at) = self.now {
                    if key && time >= at {
                        self.cuts.push((from, time));
                        self.now = Now::Runs;
                    }
                }
                if let Some(at) = self.at(time, 0) {
                    out(kind, at, data);
                }
                if self.now == Now::Runs {
                    for (track, time, data) in std::mem::take(&mut self.waits) {
                        self.pass(Kind::Sound(track), time, &data, out);
                    }
                }
            }
            Kind::Sound(track) => {
                if let Now::Paused(from) | Now::Goes(from, _) = self.now {
                    if time >= from {
                        if self.is_paused() {
                            self.waits.retain(|w| w.1 >= time - 2 * FRAME);
                        }
                        self.waits.push((track, time, data.to_vec()));
                        return;
                    }
                }
                // The last frame before a pause may end after it began by
                // nearly one, so the next may begin as much before its end.
                let Some(at) = self.at(time, FRAME) else {
                    return;
                };
                let track = usize::from(track);
                if self.runs.len() <= track {
                    self.runs.resize(track + 1, None);
                }
                let (first, frames) = self.runs[track].unwrap_or((at, 0));
                // Only after a pause can one come that is not the next.
                if frames > 0 && at < first + long(frames) - FRAME / 2 {
                    return;
                }
                self.runs[track] = Some((first, frames + 1));
                out(kind, at, data);
            }
        }
    }

    /// Where a moment is in the file: during a pause, where that began.
    pub fn moment(&self, time: i64) -> i64 {
        let from = match self.now {
            Now::Paused(from) | Now::Goes(from, _) => time.min(from),
            Now::Runs => time,
        };
        self.at(from, 0).unwrap_or_else(|| {
            let cut = self.cuts.iter().find(|(a, b)| (*a..*b).contains(&from));
            let before = |to: i64| self.at(to - 1, 0).map_or(to, |t| t + 1);
            cut.map_or(from, |(a, _)| before(*a))
        })
    }

    /// `time` in the file; what is at most `early` before the end of a pause
    /// is after it.
    fn at(&self, time: i64, early: i64) -> Option<i64> {
        if let Now::Paused(from) | Now::Goes(from, _) = self.now {
            if time >= from {
                return None;
            }
        }
        let mut out = 0;
        for (from, to) in &self.cuts {
            if time < *from {
                break;
            }
            if time < to - early {
                return None;
            }
            out += to - from;
        }
        Some(time - out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 10_000_000;
    const KEY: Kind = Kind::Video { key: true };
    const PICTURE: Kind = Kind::Video { key: false };

    impl Gate {
        /// When one packet is in the file.
        fn takes(&mut self, kind: Kind, time: i64) -> Option<i64> {
            let mut at = None;
            self.pass(kind, time, &[], &mut |k, t, _| {
                assert!(k == kind && at.is_none());
                at = Some(t);
            });
            at
        }
    }

    #[test]
    fn what_comes_during_a_pause_is_not_there_and_the_rest_joins() {
        let mut g = Gate::default();
        assert_eq!(g.takes(KEY, S), Some(S));
        g.pause(2 * S);
        assert!(g.is_paused());
        // One from before it may still come.
        assert_eq!(g.takes(PICTURE, 2 * S - 1), Some(2 * S - 1));
        assert_eq!(g.takes(PICTURE, 2 * S), None);
        assert_eq!(g.takes(KEY, 3 * S), None);
        g.go_on(5 * S);
        assert!(!g.is_paused());
        assert_eq!(g.takes(PICTURE, 5 * S), None, "no key frame yet");
        assert_eq!(g.takes(KEY, 5 * S + 7), Some(2 * S));
        assert_eq!(g.takes(PICTURE, 6 * S + 7), Some(3 * S));
        // Asked twice is once.
        g.go_on(7 * S);
        g.pause(8 * S + 7);
        g.pause(9 * S);
        g.go_on(9 * S);
        g.pause(10 * S);
        g.go_on(11 * S);
        assert_eq!(g.takes(KEY, 12 * S), Some(5 * S));
    }

    /// The encoder needs longer for a picture than sound does.
    #[test]
    fn sound_that_comes_before_its_key_frame_waits_for_it() {
        let sound = Kind::Sound(0);
        let mut g = Gate::default();
        g.takes(KEY, 0);
        for i in 0..47 {
            assert!(g.takes(sound, i * FRAME).is_some());
        }
        g.pause(S);
        g.go_on(3 * S);
        for i in 141..150 {
            assert_eq!(g.takes(sound, i * FRAME), None);
        }
        let mut came = Vec::new();
        let key = 3 * S + S / 60;
        g.pass(KEY, key, &[], &mut |k, t, _| came.push((k, t)));
        assert_eq!(came[0], (KEY, S));
        // From the one nearest to the last one's end on, and all of them.
        assert_eq!(came[1].0, sound);
        assert!((came[1].1 - 47 * FRAME).abs() <= FRAME / 2, "{came:?}");
        assert_eq!(
            came.len(),
            1 + 149 - ((came[1].1 + key - S) / FRAME) as usize + 1
        );
        // Only the last moment of a pause waits.
        g.pause(5 * S);
        for i in 0..1000 {
            assert_eq!(g.takes(sound, 5 * S + i * FRAME), None);
        }
        assert!(g.waits.len() <= 3, "{}", g.waits.len());
    }

    /// A file counts 1024 samples a frame, and no hundred nanoseconds: ten
    /// hours of rounded ones were 56 ms.
    #[test]
    fn a_pause_after_ten_hours_joins_as_one_after_a_minute() {
        let sound = Kind::Sound(0);
        let mut g = Gate::default();
        g.takes(KEY, 0);
        let frames = 10 * 3600 * 48_000 / 1024;
        for i in 0..frames {
            assert!(g.takes(sound, long(i)).is_some());
        }
        let at = long(frames);
        g.pause(at);
        g.go_on(at + S);
        g.takes(KEY, at + S);
        // From a third of a frame before the end on.
        let off = |i: i64| at + S - FRAME / 3 + long(i);
        let first = (0..5).find_map(|i| g.takes(sound, off(i))).unwrap();
        assert!((first - at).abs() <= FRAME / 2 + 1, "{} off", first - at);
    }

    #[test]
    fn a_moment_in_a_pause_is_where_that_began() {
        let mut g = Gate::default();
        assert_eq!(g.moment(S), S);
        g.pause(2 * S);
        assert_eq!(g.moment(3 * S), 2 * S);
        g.go_on(4 * S);
        assert_eq!(g.moment(4 * S), 2 * S);
        g.takes(KEY, 5 * S);
        assert_eq!(g.moment(6 * S), 3 * S);
        assert_eq!(g.moment(3 * S), 2 * S);
    }

    proptest::proptest! {
        /// The file's own count of the sound's frames stays with their
        /// times, whatever the pauses are, and pictures never go back.
        #[test]
        fn sound_stays_with_the_picture_through_every_pause(
            pauses in proptest::collection::vec((1i64..300, 0i64..300), 0..20),
            offset in 0i64..FRAME,
            // Sound comes so long after its picture, or before.
            late in -S / 5..S / 5,
        ) {
            let mut g = Gate::default();
            let period = S / 60;
            let sound = Kind::Sound(0);
            let (mut frames, mut first) = (0i64, None);
            let mut last = -1;
            let mut heard = 0i64;
            let mut time = 0;
            let mut key = true;
            let mut far = 0;
            let mut hear = |at: i64| {
                let first = *first.get_or_insert(at);
                far = far.max((first + long(frames) - at).abs());
                frames += 1;
            };
            for (runs, waits) in pauses {
                for i in 0..runs + waits {
                    let shown = i < runs;
                    if i == runs {
                        g.pause(time);
                    }
                    let kind = Kind::Video { key: shown && std::mem::take(&mut key) };
                    let mut seen = None;
                    g.pass(kind, time, &[], &mut |k, t, _| {
                        if k == sound { hear(t) } else { seen = Some(t) }
                    });
                    proptest::prop_assert_eq!(seen.is_some(), shown);
                    if let Some(at) = seen {
                        proptest::prop_assert!(at > last, "{} after {}", at, last);
                        last = at;
                    }
                    time += period;
                    while offset + long(heard) < time - late {
                        let t = offset + long(heard);
                        heard += 1;
                        g.pass(sound, t, &[], &mut |_, t, _| hear(t));
                    }
                }
                if waits == 0 {
                    g.pause(time);
                }
                g.go_on(time);
                key = true;
            }
            proptest::prop_assert!(far <= FRAME / 2 + 1, "{} off", far);
        }
    }
}
