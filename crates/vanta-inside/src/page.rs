//! The page of memory the recorder shares with the library in the game. The
//! recorder makes it, under a name with the game's process number, before
//! the library is loaded; the library writes where the newest picture is.
//!
//! Neither side ever waits for the other. The pictures are in [`SLOTS`]
//! textures. A graphics card that has much to do is a few pictures behind
//! the game: the recorder takes the newest one that is drawn to its end, and
//! the library leaves that one alone, and draws in one that is older, not
//! held by the recorder, and has been read to the end. When there is none,
//! that picture is not taken.

use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering::SeqCst};

/// "VNTi", and the shape of [`Page`]: another one is left alone.
pub const MAGIC: u32 = 0x6954_4E56;
pub const SHAPE: u32 = 1;

/// One held by the recorder, one still being read, one that is the newest
/// drawn, and three the graphics card has yet to draw: as many as Windows
/// lets a game be ahead of it.
pub const SLOTS: usize = 6;

/// No slot.
pub const NONE: u32 = u32::MAX;

/// The page's name, for the game with this process number.
pub fn name(pid: u32) -> String {
    format!("Local\\VANTA-inside-{pid}")
}

/// What the recorder wants of the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Want {
    /// Nothing for now: the game draws as if nobody was there.
    Rest = 0,
    Pictures = 1,
    /// Put everything back as it was, and go.
    Leave = 2,
}

/// How the library is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    /// Not there (yet).
    Absent = 0,
    /// In place.
    Ready = 1,
    /// It cannot, or may not: see [`Page::why`].
    Refused = 2,
    /// It put everything back.
    Gone = 3,
}

/// Why the library does not work in this game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Why {
    Nothing = 0,
    /// The game does not draw with Direct3D 11 or 12 (yet).
    NotDirect3D = 1,
    /// What is to be replaced is not as Windows made it: another program is
    /// there, or Windows is a version not known.
    Foreign = 2,
    /// The game's pictures are of a kind that is not taken.
    Kind = 3,
    /// Windows or the driver is too old, or said no.
    Failed = 4,
    /// Something went wrong while a picture was taken: never again in this
    /// run of the game.
    Fault = 5,
}

/// A handle that is of the game's process. 0: none.
pub type Handle = AtomicU64;

/// See the top of this file. Every number is one a stray write cannot turn
/// into a crash: slots are checked, handles are Windows' to check.
#[repr(C)]
#[derive(Debug)]
pub struct Page {
    pub magic: AtomicU32,
    pub shape: AtomicU32,
    /// [`Want`].
    pub want: AtomicU32,
    /// [`State`].
    pub state: AtomicU32,
    /// [`Why`].
    pub why: AtomicU32,
    /// The recorder's process, for the library to know when it is gone.
    pub recorder: AtomicU32,
    /// The window whose pictures are wanted.
    pub window: AtomicU64,
    /// The least time between two pictures, in ticks of the performance
    /// counter.
    pub least: AtomicI64,
    /// Rung by the library for each picture, and by the recorder when
    /// `want` is another.
    pub bell: Handle,
    pub ask: Handle,
    /// Counts the pictures drawn, on the graphics card.
    pub drawn: Handle,
    /// Counts what the recorder has read to the end, on the graphics card.
    pub read: Handle,

    /// Another number each time the textures are others (the game's size
    /// changed). 0: there are none.
    pub round: AtomicU32,
    pub width: AtomicU32,
    pub height: AtomicU32,
    /// The slot the library draws in now, or [`NONE`].
    pub drawing: AtomicU32,
    /// The slot the recorder shows, or [`NONE`].
    pub held: AtomicU32,
    /// The slot it is about to show, or [`NONE`].
    pub taking: AtomicU32,
    pub slots: [Slot; SLOTS],
}

#[repr(C)]
#[derive(Debug, Default)]
pub struct Slot {
    /// The texture, of the game's process.
    pub texture: Handle,
    /// Its picture is there once `drawn` has counted this far. 0: it has
    /// none.
    pub number: AtomicU64,
    /// When it was drawn, in ticks of the performance counter.
    pub at: AtomicI64,
    /// It is read to the end once `read` has counted this far.
    pub free: AtomicU64,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            magic: AtomicU32::new(MAGIC),
            shape: AtomicU32::new(SHAPE),
            want: AtomicU32::new(Want::Rest as u32),
            state: AtomicU32::new(State::Absent as u32),
            why: AtomicU32::new(Why::Nothing as u32),
            recorder: AtomicU32::new(0),
            window: AtomicU64::new(0),
            least: AtomicI64::new(0),
            bell: Handle::new(0),
            ask: Handle::new(0),
            drawn: Handle::new(0),
            read: Handle::new(0),
            round: AtomicU32::new(0),
            width: AtomicU32::new(0),
            height: AtomicU32::new(0),
            drawing: AtomicU32::new(NONE),
            held: AtomicU32::new(NONE),
            taking: AtomicU32::new(NONE),
            slots: Default::default(),
        }
    }
}

impl Page {
    /// Whether it is one of ours, of this shape.
    pub fn is_ours(&self) -> bool {
        self.magic.load(SeqCst) == MAGIC && self.shape.load(SeqCst) == SHAPE
    }

    pub fn want(&self) -> Want {
        match self.want.load(SeqCst) {
            1 => Want::Pictures,
            2 => Want::Leave,
            _ => Want::Rest,
        }
    }

    pub fn state(&self) -> State {
        match self.state.load(SeqCst) {
            1 => State::Ready,
            2 => State::Refused,
            3 => State::Gone,
            _ => State::Absent,
        }
    }

    pub fn why(&self) -> Why {
        match self.why.load(SeqCst) {
            1 => Why::NotDirect3D,
            2 => Why::Foreign,
            3 => Why::Kind,
            4 => Why::Failed,
            5 => Why::Fault,
            _ => Why::Nothing,
        }
    }

    pub fn refuse(&self, why: Why) {
        self.why.store(why as u32, SeqCst);
        self.state.store(State::Refused as u32, SeqCst);
    }

    /// The library's: a slot to draw in, `done` being how far `read` has
    /// counted, and `ready` how far `drawn` has. The one drawn longest ago
    /// first.
    pub fn to_draw_in(&self, ready: u64, done: u64) -> Option<usize> {
        let number = |i: usize| self.slots[i].number.load(SeqCst);
        let mut order: [usize; SLOTS] = std::array::from_fn(|i| i);
        order.sort_unstable_by_key(|&i| number(i));
        let drawn = |i: &usize| (1..=ready).contains(&number(*i));
        let newest = order.iter().copied().rfind(drawn);
        for i in order {
            let read = self.slots[i].free.load(SeqCst) <= done;
            if number(i) > ready || Some(i) == newest || !read {
                continue;
            }
            // Each side says first which one it means, and then looks at
            // the other's word: one of the two sees it, at least.
            self.drawing.store(i as u32, SeqCst);
            // In this order: a slot goes from the one word to the other.
            let taking = self.taking.load(SeqCst);
            if taking != i as u32 && self.held.load(SeqCst) != i as u32 {
                return Some(i);
            }
        }
        self.drawing.store(NONE, SeqCst);
        None
    }

    /// The library's: slot `i` has picture `number`, drawn `at`.
    pub fn drew(&self, i: usize, number: u64, at: i64) {
        self.slots[i].at.store(at, SeqCst);
        self.slots[i].number.store(number, SeqCst);
        self.drawing.store(NONE, SeqCst);
    }

    /// The library's: textures of this size, behind these handles, take the
    /// place of the ones before.
    pub fn renew(&self, size: (u32, u32), textures: [u64; SLOTS]) {
        self.width.store(size.0, SeqCst);
        self.height.store(size.1, SeqCst);
        for (slot, texture) in self.slots.iter().zip(textures) {
            slot.number.store(0, SeqCst);
            slot.texture.store(texture, SeqCst);
            slot.free.store(0, SeqCst);
        }
        // Never 0 again.
        let round = self.round.load(SeqCst).wrapping_add(1).max(1);
        self.round.store(round, SeqCst);
    }

    /// The recorder's: holds the newest picture the graphics card has drawn
    /// (`ready`), if that is newer than number `seen`. The one held before
    /// is let go: it is free once `read` has counted to `reads`.
    pub fn hold(&self, seen: u64, ready: u64, reads: u64) -> Option<(usize, u64, i64)> {
        let numbers = self.slots.iter().map(|s| s.number.load(SeqCst));
        let (i, number) = numbers
            .enumerate()
            .filter(|(_, n)| *n > seen && *n <= ready)
            .max_by_key(|(_, n)| *n)?;
        let slot = self.slots.get(i)?;
        // As in `to_draw_in`.
        self.taking.store(i as u32, SeqCst);
        let its = self.drawing.load(SeqCst) == i as u32;
        if its || slot.number.load(SeqCst) != number {
            self.taking.store(NONE, SeqCst);
            return None;
        }
        let at = slot.at.load(SeqCst);
        let before = self.held.load(SeqCst);
        if let Some(old) = self.slots.get(before as usize) {
            old.free.store(reads, SeqCst);
        }
        self.held.store(i as u32, SeqCst);
        self.taking.store(NONE, SeqCst);
        Some((i, number, at))
    }

    /// The recorder's: the picture that is drawn next, `ready` being how far
    /// the graphics card is.
    pub fn next_after(&self, ready: u64) -> Option<u64> {
        let numbers = self.slots.iter().map(|s| s.number.load(SeqCst));
        numbers.filter(|n| *n > ready).min()
    }

    /// The recorder's: holds nothing any more.
    pub fn let_go(&self, reads: u64) {
        let before = self.held.swap(NONE, SeqCst);
        if let Some(old) = self.slots.get(before as usize) {
            old.free.store(reads, SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_see_the_same_page() {
        // The library is built apart from the recorder: a shape that moved
        // needs another number in `SHAPE`.
        assert_eq!(size_of::<Slot>(), 32);
        assert_eq!(std::mem::offset_of!(Page, window), 24);
        assert_eq!(std::mem::offset_of!(Page, round), 72);
        assert_eq!(std::mem::offset_of!(Page, slots), 96);
        assert_eq!(size_of::<Page>(), 96 + SLOTS * 32);
        assert!(Page::default().is_ours());
        assert_eq!(name(12), "Local\\VANTA-inside-12");
    }

    #[test]
    fn words_that_are_none_change_nothing() {
        let p = Page::default();
        for (field, n) in [(&p.want, 9), (&p.state, 77), (&p.why, 1000)] {
            field.store(n, SeqCst);
        }
        assert_eq!(p.want(), Want::Rest);
        assert_eq!(p.state(), State::Absent);
        assert_eq!(p.why(), Why::Nothing);
        p.held.store(4_000, SeqCst);
        p.let_go(1);
        assert_eq!(p.hold(0, 9, 0), None);
        p.refuse(Why::Foreign);
        assert_eq!((p.state(), p.why()), (State::Refused, Why::Foreign));
    }

    #[test]
    fn a_picture_that_is_held_is_never_drawn_over() {
        // The card this many pictures behind the game; the recorder takes
        // every third or every one, and what it reads takes four turns.
        for (behind, every) in [(0, 3), (1, 1), (3, 1), (3, 3), (9, 2)] {
            let p = Page::default();
            p.renew((640, 360), [1, 2, 3, 4, 5, 6]);
            let (mut held, mut seen, mut had) = (None, 0, 0);
            for n in 1..500u64 {
                let (ready, read) = ((n - 1).saturating_sub(behind), n.saturating_sub(4));
                if let Some(i) = p.to_draw_in(ready, read) {
                    assert_ne!(Some(i), held, "{n}");
                    p.drew(i, n, n as i64 * 10);
                }
                if n % every == 0 {
                    if let Some((i, number, at)) = p.hold(seen, ready, n) {
                        assert!(number > seen && number <= ready);
                        assert_eq!(at, number as i64 * 10);
                        (held, seen, had) = (Some(i), number, had + 1);
                    }
                }
            }
            // However far behind, they come.
            assert!(seen > 470, "{behind}: {seen}");
            assert!(had > 90, "{behind}, {every}: {had}");
            p.let_go(500);
            assert_eq!(p.held.load(SeqCst), NONE);
        }
    }

    #[test]
    fn a_picture_not_drawn_or_read_to_the_end_waits() {
        let p = Page::default();
        p.renew((64, 64), [1, 2, 3, 4, 5, 6]);
        let first = p.to_draw_in(0, 0).unwrap();
        p.drew(first, 1, 10);
        assert_eq!(p.hold(0, 0, 0), None, "the card is not there yet");
        assert_eq!(p.next_after(0), Some(1));
        assert_eq!(p.hold(0, 1, 0), Some((first, 1, 10)));
        assert_eq!(p.hold(1, 1, 0), None, "seen already");
        let second = p.to_draw_in(1, 0).unwrap();
        p.drew(second, 2, 20);
        assert_eq!(p.hold(1, 2, 7), Some((second, 2, 20)));
        assert_eq!(p.next_after(2), None);
        // The first is let go, and free only once it was read (7).
        for i in 0..SLOTS {
            if i != first && i != second {
                p.slots[i].free.store(99, SeqCst);
            }
        }
        assert_eq!(p.to_draw_in(2, 6), None);
        assert_eq!(p.to_draw_in(2, 7), Some(first));
        // Nobody takes it while the library draws in it, and nobody draws
        // in it while the card does.
        assert_eq!(p.hold(0, 1, 0), None);
        p.drew(first, 3, 30);
        assert_eq!(p.to_draw_in(2, 7), None);
    }

    #[test]
    fn the_newest_drawn_is_left_for_the_recorder() {
        let p = Page::default();
        p.renew((64, 64), [1, 2, 3, 4, 5, 6]);
        for n in 1..=SLOTS as u64 {
            let i = p.to_draw_in(0, 0).unwrap();
            p.drew(i, n, 0);
        }
        // All wait for the card, but the first.
        assert_eq!(p.to_draw_in(1, 0), None);
        let oldest = p.to_draw_in(2, 0).unwrap();
        assert_eq!(p.slots[oldest].number.load(SeqCst), 1);
        assert_eq!(p.hold(0, 2, 0).map(|(_, n, _)| n), Some(2));
    }

    /// Both sides at once, each on a thread of its own.
    #[test]
    fn two_threads_never_meet_in_one_slot() {
        let p = std::sync::Arc::new(Page::default());
        p.renew((64, 64), [1, 2, 3, 4, 5, 6]);
        let words: std::sync::Arc<[AtomicU64; SLOTS]> = Default::default();
        let drawn: std::sync::Arc<AtomicU64> = Default::default();
        const LAST: u64 = 60_000;
        let library = {
            let (p, words) = (std::sync::Arc::clone(&p), std::sync::Arc::clone(&words));
            let drawn = std::sync::Arc::clone(&drawn);
            std::thread::spawn(move || {
                for n in 1..=LAST {
                    let ready = n.saturating_sub(3);
                    drawn.store(ready, SeqCst);
                    if let Some(i) = p.to_draw_in(ready, n) {
                        words[i].store(n, SeqCst);
                        p.drew(i, n, 0);
                    }
                }
            })
        };
        let (mut seen, mut had) = (0, 0);
        while !library.is_finished() {
            if let Some((i, n, _)) = p.hold(seen, drawn.load(SeqCst), 0) {
                for _ in 0..20 {
                    assert_eq!(words[i].load(SeqCst), n, "drawn over while held");
                }
                (seen, had) = (n, had + 1);
            }
        }
        library.join().unwrap();
        assert!(had > 0);
    }
}
