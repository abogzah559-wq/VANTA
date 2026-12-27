//! Two ways numbers cross a page of memory while neither side waits
//! (`06` M2): the settings to the effect, the meters back from it.
//!
//! Both are right however either side is stopped, and whatever the other
//! side writes: what does not fit together is not taken.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::settings::{Words, WORDS};

/// The newest settings: three letters, one with the writer, one with the
/// reader, one between them. Zeroes: nothing was sent yet.
#[repr(C)]
#[derive(Debug)]
pub struct Mailbox {
    /// The letter between them, and whether it is new.
    between: AtomicU32,
    writers: AtomicU32,
    readers: AtomicU32,
    letters: [Letter; 3],
}

#[repr(C)]
#[derive(Debug)]
struct Letter {
    words: [AtomicU32; WORDS],
    seal: AtomicU32,
}

const NEW: u32 = 4;
/// Who has which letter while all is zeroes.
const BETWEEN: u32 = 0;
const WRITERS: u32 = 1;
const READERS: u32 = 2;

/// The letter a number stands for: the same for zeroes as after a million.
fn letter(number: u32, first: u32) -> usize {
    (((number & 3) + first) % 3) as usize
}

fn number(letter: usize, first: u32) -> u32 {
    (letter as u32 + 3 - first) % 3
}

/// A sum nothing torn or empty has by chance.
fn seal(words: &Words) -> u32 {
    words.iter().fold(0x811C_9DC5, |h, w| {
        (h ^ w).wrapping_mul(0x0100_0193).rotate_left(5)
    })
}

impl Default for Mailbox {
    fn default() -> Self {
        Mailbox {
            between: AtomicU32::new(0),
            writers: AtomicU32::new(0),
            readers: AtomicU32::new(0),
            letters: std::array::from_fn(|_| Letter {
                words: std::array::from_fn(|_| AtomicU32::new(0)),
                seal: AtomicU32::new(0),
            }),
        }
    }
}

impl Mailbox {
    /// Sends `words`; what was sent before and not taken is forgotten. One
    /// writer at a time: the app.
    pub fn send(&self, words: &Words) {
        let mine = letter(self.writers.load(Ordering::Relaxed), WRITERS);
        let to = &self.letters[mine];
        for (to, w) in to.words.iter().zip(words) {
            to.store(*w, Ordering::Relaxed);
        }
        to.seal.store(seal(words), Ordering::Relaxed);
        let was = self
            .between
            .swap(number(mine, BETWEEN) | NEW, Ordering::AcqRel);
        self.writers
            .store(number(letter(was, BETWEEN), WRITERS), Ordering::Relaxed);
    }

    /// The newest settings, once. One reader at a time: the effect that has
    /// the seat. For the audio engine's own thread.
    pub fn take(&self) -> Option<Words> {
        if self.between.load(Ordering::Relaxed) & NEW == 0 {
            return None;
        }
        let mine = letter(self.readers.load(Ordering::Relaxed), READERS);
        let was = self.between.swap(number(mine, BETWEEN), Ordering::AcqRel);
        self.readers
            .store(number(letter(was, BETWEEN), READERS), Ordering::Relaxed);
        self.last()
    }

    /// The settings taken last, by whoever had the seat before.
    pub fn last(&self) -> Option<Words> {
        let mine = letter(self.readers.load(Ordering::Relaxed), READERS);
        let from = &self.letters[mine];
        let words: Words = std::array::from_fn(|i| from.words[i].load(Ordering::Relaxed));
        (from.seal.load(Ordering::Relaxed) == seal(&words)).then_some(words)
    }
}

/// The numbers of one reading of the meters.
pub const NUMBERS: usize = 24;
pub type Numbers = [f32; NUMBERS];
/// The readings kept: a third of a second of them.
const KEPT: usize = 32;

/// The meters' readings, one for each block of sound.
#[repr(C)]
#[derive(Debug)]
pub struct Meters {
    /// The readings written since the seat was taken.
    written: AtomicU32,
    readings: [Reading; KEPT],
}

#[repr(C)]
#[derive(Debug)]
struct Reading {
    /// Which it is, one more than its number; 0 while it is being written.
    which: AtomicU32,
    numbers: [AtomicU32; NUMBERS],
}

impl Default for Meters {
    fn default() -> Self {
        Meters {
            written: AtomicU32::new(0),
            readings: std::array::from_fn(|_| Reading {
                which: AtomicU32::new(0),
                numbers: std::array::from_fn(|_| AtomicU32::new(0)),
            }),
        }
    }
}

impl Meters {
    /// Writes a reading over the oldest one. For the audio engine's own
    /// thread.
    pub fn write(&self, numbers: &Numbers) {
        let n = self.written.load(Ordering::Relaxed);
        let to = &self.readings[n as usize % KEPT];
        to.which.store(0, Ordering::Release);
        std::sync::atomic::fence(Ordering::SeqCst);
        for (to, v) in to.numbers.iter().zip(numbers) {
            to.store(v.to_bits(), Ordering::Relaxed);
        }
        to.which.store(n.wrapping_add(1).max(1), Ordering::Release);
        self.written.store(n.wrapping_add(1), Ordering::Release);
    }

    /// Every reading since `seen`, from the oldest, as far as they are
    /// still there; `seen` becomes the newest.
    pub fn read(&self, seen: &mut u32, mut with: impl FnMut(&Numbers)) {
        let written = self.written.load(Ordering::Acquire);
        let mut n = *seen;
        // A seat taken anew begins at nothing.
        if written.wrapping_sub(n) > KEPT as u32 - 2 {
            n = written.saturating_sub(KEPT as u32 - 2);
        }
        while n != written {
            let from = &self.readings[n as usize % KEPT];
            let which = from.which.load(Ordering::Acquire);
            let numbers: Numbers =
                std::array::from_fn(|i| f32::from_bits(from.numbers[i].load(Ordering::Relaxed)));
            std::sync::atomic::fence(Ordering::SeqCst);
            let same = from.which.load(Ordering::Relaxed) == which;
            if same && which == n.wrapping_add(1).max(1) && numbers.iter().all(|v| v.is_finite()) {
                with(&numbers);
            }
            n = n.wrapping_add(1);
        }
        *seen = written;
    }

    /// The seat is another effect's now.
    pub fn begin(&self) {
        self.written.store(0, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    /// Words that all say the same, but for the first.
    fn words(n: u32) -> Words {
        std::array::from_fn(|i| n.wrapping_mul(i as u32 + 1))
    }

    #[test]
    fn the_newest_is_taken_once_and_is_still_there_for_the_next() {
        let post = Mailbox::default();
        assert_eq!(post.take(), None);
        assert_eq!(post.last(), None, "zeroes are no settings");
        post.send(&words(1));
        post.send(&words(2));
        assert_eq!(post.take(), Some(words(2)));
        assert_eq!(post.take(), None);
        assert_eq!(post.last(), Some(words(2)));
        for n in 3..50 {
            post.send(&words(n));
            if n % 3 == 0 {
                assert_eq!(post.take(), Some(words(n)));
            }
        }
    }

    #[test]
    fn a_letter_that_was_touched_is_not_taken() {
        let post = Mailbox::default();
        post.send(&words(7));
        for l in &post.letters {
            l.words[80].fetch_add(1, Ordering::Relaxed);
        }
        assert_eq!(post.take(), None);
        // Nonsense in the numbers themselves is no reason to fail.
        post.between.store(u32::MAX, Ordering::Relaxed);
        post.writers.store(u32::MAX, Ordering::Relaxed);
        post.readers.store(77, Ordering::Relaxed);
        post.take();
        post.send(&words(8));
        post.send(&words(9));
        post.take();
        post.send(&words(10));
        assert!(post.take().is_none_or(|w| w == words(10)));
    }

    #[test]
    fn both_sides_at_once_and_nothing_is_torn() {
        let post = Mailbox::default();
        let meters = Meters::default();
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                for n in 1..100_000u32 {
                    post.send(&words(n));
                    meters.write(&[n as f32; NUMBERS]);
                }
                done.store(true, Ordering::Release);
            });
            let (mut last, mut taken, mut seen, mut told) = (0, 0, 0, 0f32);
            while !done.load(Ordering::Acquire) {
                if let Some(w) = post.take() {
                    assert_eq!(w, words(w[0]));
                    assert!(w[0] > last, "{} after {last}", w[0]);
                    last = w[0];
                    taken += 1;
                }
                meters.read(&mut seen, |n| {
                    assert_eq!(*n, [n[0]; NUMBERS]);
                    assert!(n[0] > told);
                    told = n[0];
                });
            }
            assert!(taken > 10 && told > 0.0);
            let end = post.take().or(post.last());
            assert_eq!(end, Some(words(99_999)));
        });
    }

    #[test]
    fn readings_come_in_order_and_the_old_ones_are_let_go() {
        let m = Meters::default();
        let mut seen = 0;
        let mut got = vec![];
        for n in 0..5 {
            m.write(&[n as f32; NUMBERS]);
        }
        m.read(&mut seen, |n| got.push(n[0]));
        assert_eq!(got, [0.0, 1.0, 2.0, 3.0, 4.0]);
        got.clear();
        for n in 5..200 {
            m.write(&[n as f32; NUMBERS]);
        }
        m.read(&mut seen, |n| got.push(n[0]));
        assert_eq!((got.len(), got.last()), (KEPT - 2, Some(&199.0)));
        // Another effect takes the seat.
        m.begin();
        m.write(&[7.0; NUMBERS]);
        got.clear();
        m.read(&mut seen, |n| got.push(n[0]));
        assert_eq!(got, [7.0]);
    }
}
