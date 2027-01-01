//! What an encoder hands over, against what it was given (`05` C2). Every
//! one is told to keep the pictures in their order and to begin anew with a
//! key frame when it is asked to. A card's own may do neither: pictures out
//! of their order are written over each other, and without key frames a
//! replay goes on far past its length. Here it is found out, and the video
//! side puts another encoder in its place ([`crate::win::video`]).

use std::collections::VecDeque;

/// 100 ns units in a second.
const SECOND: i64 = 10_000_000;

/// An encoder says a picture's time a little off: it counts otherwise.
const NEAR: i64 = 5_000;

/// The pictures an encoder may have at once, and more.
const MOST: usize = 64;

/// What an encoder does that it was told not to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unruly {
    /// It hands pictures over in another order than they are shown in.
    Order,
    /// It makes no key frame when it is asked for one.
    Deaf,
}

/// The pictures an encoder has, and what it made of those before.
#[derive(Debug, Default)]
pub struct Turns {
    given: VecDeque<i64>,
    /// Those a later one came before: left out, or still to come.
    passed: VecDeque<i64>,
    /// When the last key frame was.
    key: Option<i64>,
    /// The first key frame that was asked for and did not come, and how
    /// many pictures came since.
    asked: Option<(i64, u32)>,
    unruly: Option<Unruly>,
}

impl Turns {
    /// It was given the picture of this time; `key`: it is to be one that
    /// needs no other.
    pub fn give(&mut self, time: i64, key: bool) {
        if self.given.len() == MOST {
            self.given.pop_front();
        }
        self.given.push_back(time);
        if key {
            self.asked.get_or_insert((time, 0));
        }
    }

    /// It handed a picture over and says that it is the one of `said`. Gives
    /// the time of the picture it is: what an encoder says is not taken for
    /// it. Nothing for one that nobody gave, or that came out of its turn.
    pub fn take(&mut self, said: Option<i64>, key: bool) -> Option<i64> {
        let is = |t: &i64| said.is_some_and(|s| (s - t).abs() <= NEAR);
        if self.passed.iter().any(is) {
            self.unruly = Some(Unruly::Order);
            return None;
        }
        // One that counts its own time is taken at its turn.
        let at = self.given.iter().position(is).unwrap_or(0);
        self.passed.extend(self.given.drain(..at));
        while self.passed.len() > MOST {
            self.passed.pop_front();
        }
        let time = self.given.pop_front()?;
        if key {
            self.key = Some(time);
            self.asked = None;
        } else if let Some((first, since)) = &mut self.asked {
            *since += u32::from(time > *first);
            // It may come a few pictures late.
            if *since >= 2 && time - *first >= SECOND * 9 / 10 {
                self.unruly.get_or_insert(Unruly::Deaf);
            }
        }
        Some(time)
    }

    /// What it does that it must not, if another is to take its place now: at
    /// once for the order, and for key frames when there was none for longer
    /// than twice `every`. One that makes them by its own count is left in
    /// peace while the count does.
    pub fn unruly(&self, now: i64, every: i64) -> Option<Unruly> {
        let long = |key: i64| now - key >= 2 * every + SECOND;
        self.unruly
            .filter(|u| *u == Unruly::Order || self.key.is_none_or(long))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sixtieth of a second.
    const EACH: i64 = SECOND / 60;
    const EVERY: i64 = 2 * SECOND;

    #[test]
    fn what_comes_in_its_order_has_the_time_it_was_given_with() {
        // To the unit, off by a little, by its own count, not at all.
        let says: [fn(i64) -> Option<i64>; 4] = [
            |t| Some(t),
            |t| Some(t - 1_200),
            |t| Some(t - 900 * SECOND),
            |_| None,
        ];
        for says in says {
            let mut t = Turns::default();
            // It has three of them at any time.
            for n in 0..600 {
                let time = 1000 * SECOND + n * EACH;
                t.give(time, n % 120 == 0);
                if n >= 3 {
                    let before = time - 3 * EACH;
                    let key = (n - 3) % 120 == 0;
                    assert_eq!(t.take(says(before), key), Some(before));
                }
                assert_eq!(t.unruly(time, EVERY), None);
            }
        }
    }

    #[test]
    fn a_picture_left_out_is_no_disorder() {
        let mut t = Turns::default();
        for n in 0..10 {
            t.give(n * EACH, n == 0);
        }
        for n in [0, 1, 4, 5, 9] {
            assert_eq!(t.take(Some(n * EACH), n == 0), Some(n * EACH));
        }
        assert_eq!(t.unruly(10 * EACH, EVERY), None);
        // One that nobody gave.
        assert_eq!(t.take(Some(10 * EACH), false), None);
    }

    #[test]
    fn pictures_out_of_their_order_are_found_out() {
        let mut t = Turns::default();
        for n in 0..7 {
            t.give(n * EACH, n == 0);
        }
        // As they are encoded when some are made of a later one.
        assert_eq!(t.take(Some(0), true), Some(0));
        assert_eq!(t.take(Some(3 * EACH), false), Some(3 * EACH));
        assert_eq!(t.unruly(7 * EACH, EVERY), None);
        assert_eq!(t.take(Some(EACH), false), None);
        assert_eq!(t.unruly(7 * EACH, EVERY), Some(Unruly::Order));
    }

    /// Gives and takes `fps` pictures a second for `secs`, asks for a key
    /// frame every two seconds, and gets one every `count` pictures. When
    /// another encoder is to take over, if ever.
    fn another(fps: i64, secs: i64, count: i64) -> Option<i64> {
        let mut t = Turns::default();
        let mut asked = 0;
        for n in 0..fps * secs {
            let time = n * SECOND / fps;
            let ask = time >= asked;
            if ask {
                asked = time + EVERY;
            }
            t.give(time, ask);
            t.take(Some(time), n % count == 0);
            if t.unruly(time, EVERY).is_some() {
                return Some(time / SECOND);
            }
        }
        None
    }

    #[test]
    fn one_that_makes_no_key_frames_is_found_out_in_time() {
        // Never one again, whatever the rate.
        assert_eq!(another(60, 20, i64::MAX), Some(5));
        assert_eq!(another(1, 20, i64::MAX), Some(5));
        // By its own count, which is that of 144 pictures a second: as good
        // as asked for while there are so many, and five minutes apart when
        // nothing moves.
        assert_eq!(another(144, 60, 288), None);
        assert_eq!(another(60, 60, 288), None);
        assert_eq!(another(1, 600, 288), Some(5));
        // A picture or two late.
        let mut t = Turns::default();
        for n in 0..1200 {
            t.give(n * EACH, n % 120 == 0);
            t.take(Some(n * EACH), n % 120 == 2 || n == 0);
            assert_eq!(t.unruly(n * EACH, EVERY), None);
        }
    }
}
