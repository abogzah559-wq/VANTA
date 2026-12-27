//! How each program's frames reach the screen: its present mode (`04`
//! S5.5), for diagnostics and the self-test that tells whether the overlay
//! takes a game out of independent flip.
//!
//! The rules are PresentMon's (Intel, MIT; written again here, see
//! `THIRD_PARTY.md`), reduced to what the mode needs. A present begins
//! with the runtime's `Present` event on the program's thread; the
//! graphics kernel's and Win32k's events on that thread during the call
//! say how it was handed over (a Direct3D 12 program's runtime hands it
//! to the kernel on another of its threads: that thread's events go to the
//! oldest of the program's presents nothing has told of yet, until it
//! submits it):
//!
//! - a blit: a copy to the front buffer, or (redirected) a copy the
//!   desktop compositor makes from the program's surface on the processor;
//! - a flip: the legacy full-screen flip;
//! - a composition surface token (Win32k): a flip-model present the
//!   compositor takes (Composed Flip); a present history with a model
//!   other than GDI's does the same, and turns a copy to the front buffer
//!   into a copy the compositor makes on the graphics card.
//!
//! Later events, matched to the present by its token or by the sequence
//! number the kernel gave its submission, change the mode as the
//! compositor decides: a token shown "in frame" with independent flip, an
//! independent flip, or a flip the kernel makes without the compositor
//! (`MMIOFlip`, or on Windows 11 `MMIOFlipMultiPlaneOverlay`, the
//! program's buffer flipped onto a plane of the screen), make a composed
//! flip an independent flip; a vertical blank that shows
//! more than one plane with it makes it an independent flip the hardware
//! composes (a multiplane overlay).
//!
//! A present counts once it is [`SETTLE_MS`] old (time for those later
//! events) by the events' own clock: the latest event's time
//! ([`Modes::settle_to_events`]). Events come late, a buffer at a time, a
//! second or more after they happen; a clock of their own counts the
//! presents of a late buffer as those of any other. A program's mode is
//! the one most of its presents of the last second took, of those that
//! told one ([`Modes::told`] says how many).

use std::collections::{HashMap, VecDeque};

/// How a present reached the screen.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PresentMode {
    #[default]
    Unknown = 0,
    /// The legacy full-screen flip (exclusive full screen).
    HardwareLegacyFlip = 1,
    /// A copy straight to the front buffer.
    HardwareLegacyCopy = 2,
    /// The program's own buffers are shown without the compositor.
    HardwareIndependentFlip = 3,
    /// The same, on a plane of its own beside what the compositor shows.
    HardwareComposedIndependentFlip = 4,
    /// The compositor takes the program's buffers each frame.
    ComposedFlip = 5,
    /// The compositor copies the program's frames, on the graphics card.
    ComposedCopyGpu = 6,
    /// The compositor copies the program's frames, on the processor.
    ComposedCopyCpu = 7,
}

impl PresentMode {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::HardwareLegacyFlip,
            2 => Self::HardwareLegacyCopy,
            3 => Self::HardwareIndependentFlip,
            4 => Self::HardwareComposedIndependentFlip,
            5 => Self::ComposedFlip,
            6 => Self::ComposedCopyGpu,
            7 => Self::ComposedCopyCpu,
            _ => Self::Unknown,
        }
    }

    /// PresentMon's name for it, as the reports write it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Unknown => "Unknown",
            Self::HardwareLegacyFlip => "Hardware: Legacy Flip",
            Self::HardwareLegacyCopy => "Hardware: Legacy Copy to front buffer",
            Self::HardwareIndependentFlip => "Hardware: Independent Flip",
            Self::HardwareComposedIndependentFlip => "Hardware Composed: Independent Flip",
            Self::ComposedFlip => "Composed: Flip",
            Self::ComposedCopyGpu => "Composed: Copy with GPU GDI",
            Self::ComposedCopyCpu => "Composed: Copy with CPU GDI",
        }
    }

    /// The compositor handles every frame (the overlay costs the game
    /// something only here, or when it moves the game here).
    pub fn composed(self) -> bool {
        matches!(
            self,
            Self::ComposedFlip | Self::ComposedCopyGpu | Self::ComposedCopyCpu
        )
    }
}

/// A Win32k token: (composition surface, present count, bind).
pub type Key = (u64, u64, u64);

/// The events the mode is read from (see the module).
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The runtime's `Present` began on the program's thread.
    PresentStart { pid: u32, tid: u32 },
    /// `Blit_Info`, on a thread of process `pid`.
    Blit {
        pid: u32,
        tid: u32,
        redirected: bool,
    },
    /// `Flip_Info` or `FlipMultiPlaneOverlay_Info`.
    Flip { pid: u32, tid: u32 },
    /// `PresentHistory(Detailed)_Start`, with its present model.
    PresentHistory { pid: u32, tid: u32, model: u32 },
    /// Win32k's `TokenCompositionSurfaceObject_Info`.
    Surface { pid: u32, tid: u32, key: Key },
    /// Win32k's `TokenStateChanged_Info` to "in frame".
    InFrame { key: Key, independent: bool },
    /// `QueuePacket_Start` of a present (or a flip's) submission.
    Packet { pid: u32, tid: u32, seq: u32 },
    /// `IndependentFlip_Info`.
    IndependentFlip { seq: u32 },
    /// `MMIOFlip_Info`, or `MMIOFlipMultiPlaneOverlay_Info` (the flip
    /// Windows 11 makes of a program's buffer onto a plane of the screen;
    /// its sequence's upper half is the submission's).
    MmioFlip { seq: u32 },
    /// `VSyncDPCMultiPlane_Info` / `HSyncDPCMultiPlane_Info`: the
    /// submissions shown, and whether more than one plane showed.
    Planes { seqs: Vec<u32>, multi: bool },
}

/// The submission a flip onto a plane names: the upper half of its 64-bit
/// sequence (`MMIOFlipMultiPlaneOverlay_Info`, the multiplane vertical
/// blanks).
pub fn plane_submission(sequence: u64) -> u32 {
    (sequence >> 32) as u32
}

/// The GDI present model: its history says nothing of the mode.
const MODEL_GDI: u32 = 1;
/// The composition present model: a present history of it is not the
/// program's.
const MODEL_COMPOSITION: u32 = 7;
/// A present counts this long after it began (ms).
pub const SETTLE_MS: f64 = 300.0;
/// A program's mode is that of its presents of this last span (ms).
const SPAN_MS: f64 = 1_000.0;
/// Presents followed at most (a bound on memory).
const MOST: usize = 4_096;

struct Present {
    id: u64,
    pid: u32,
    at: f64,
    mode: PresentMode,
    /// The thread of its process that took it to the kernel, when not the
    /// one that presented (a Direct3D 12 program's).
    driver: Option<u32>,
}

/// The modes of the programs that present (see the module).
#[derive(Default)]
pub struct Modes {
    presents: VecDeque<Present>,
    next: u64,
    by_thread: HashMap<u32, u64>,
    by_key: HashMap<Key, u64>,
    by_seq: HashMap<u32, u64>,
    counted: HashMap<u32, VecDeque<(f64, PresentMode)>>,
    /// The latest time of an event taken.
    latest: f64,
}

impl Modes {
    /// Takes `event`, which happened at `at` (ms, any clock the caller
    /// keeps).
    pub fn event(&mut self, at: f64, event: Event) {
        self.latest = self.latest.max(at);
        match event {
            Event::PresentStart { pid, tid } => {
                let id = self.next;
                self.next += 1;
                self.presents.push_back(Present {
                    id,
                    pid,
                    at,
                    mode: PresentMode::Unknown,
                    driver: None,
                });
                self.by_thread.insert(tid, id);
                if self.presents.len() > MOST {
                    // The oldest count at once; those counted already stay.
                    self.settle_to_events();
                }
            }
            Event::Blit {
                pid,
                tid,
                redirected,
            } => {
                if let Some(p) = self.on_thread(pid, tid, true) {
                    if p.mode == PresentMode::Unknown {
                        p.mode = if redirected {
                            PresentMode::ComposedCopyCpu
                        } else {
                            PresentMode::HardwareLegacyCopy
                        };
                    }
                }
            }
            Event::Flip { pid, tid } => {
                if let Some(p) = self.on_thread(pid, tid, true) {
                    if p.mode == PresentMode::Unknown {
                        p.mode = PresentMode::HardwareLegacyFlip;
                    }
                }
            }
            Event::PresentHistory { pid, tid, model } => {
                if model == MODEL_GDI {
                    return;
                }
                if let Some(p) = self.on_thread(pid, tid, model != MODEL_COMPOSITION) {
                    match p.mode {
                        PresentMode::HardwareLegacyCopy => p.mode = PresentMode::ComposedCopyGpu,
                        PresentMode::Unknown if model != MODEL_COMPOSITION => {
                            p.mode = PresentMode::ComposedFlip;
                        }
                        _ => {}
                    }
                }
            }
            Event::Surface { pid, tid, key } => {
                if let Some(p) = self.on_thread(pid, tid, true) {
                    p.mode = PresentMode::ComposedFlip;
                    let id = p.id;
                    self.by_key.insert(key, id);
                }
            }
            Event::InFrame { key, independent } => {
                if let Some(id) = self.by_key.remove(&key) {
                    if let Some(p) = self.find(id) {
                        if independent && p.mode == PresentMode::ComposedFlip {
                            p.mode = PresentMode::HardwareIndependentFlip;
                        }
                    }
                }
            }
            Event::Packet { pid, tid, seq } => {
                if let Some(p) = self.on_thread(pid, tid, true) {
                    let (id, driver) = (p.id, p.driver);
                    self.by_seq.insert(seq, id);
                    // Submitted: the thread that took it to the kernel is
                    // free for the next one.
                    if driver == Some(tid) {
                        self.by_thread.remove(&tid);
                    }
                }
            }
            Event::IndependentFlip { seq } => {
                if let Some(p) = self.by_sequence(seq) {
                    p.mode = PresentMode::HardwareIndependentFlip;
                }
            }
            Event::MmioFlip { seq } => {
                if let Some(p) = self.by_sequence(seq) {
                    if p.mode == PresentMode::ComposedFlip {
                        p.mode = PresentMode::HardwareIndependentFlip;
                    }
                }
            }
            Event::Planes { seqs, multi } => {
                if !multi {
                    return;
                }
                for seq in seqs.into_iter().filter(|&s| s != 0) {
                    if let Some(p) = self.by_sequence(seq) {
                        if matches!(
                            p.mode,
                            PresentMode::HardwareIndependentFlip | PresentMode::ComposedFlip
                        ) {
                            p.mode = PresentMode::HardwareComposedIndependentFlip;
                        }
                    }
                }
            }
        }
    }

    /// Counts the presents older than [`SETTLE_MS`] at `now` and forgets
    /// what is older than a program's span.
    pub fn settle(&mut self, now: f64) {
        while self
            .presents
            .front()
            .is_some_and(|p| now - p.at >= SETTLE_MS || self.presents.len() > MOST)
        {
            let Some(p) = self.presents.pop_front() else {
                break;
            };
            self.counted
                .entry(p.pid)
                .or_default()
                .push_back((p.at, p.mode));
            let id = p.id;
            self.by_thread.retain(|_, v| *v != id);
            self.by_key.retain(|_, v| *v != id);
            self.by_seq.retain(|_, v| *v != id);
        }
        let from = now - SETTLE_MS - SPAN_MS;
        self.counted.retain(|_, list| {
            while list.front().is_some_and(|(at, _)| *at < from) {
                list.pop_front();
            }
            !list.is_empty()
        });
    }

    /// Settles (as [`Modes::settle`]) at the latest event's time: the
    /// events' own clock, whatever late they come.
    pub fn settle_to_events(&mut self) {
        self.settle(self.latest);
    }

    /// The latest time of an event taken (ms, the caller's clock).
    pub fn latest(&self) -> f64 {
        self.latest
    }

    /// The mode most of `pid`'s presents of the last second took
    /// ([`PresentMode::Unknown`] when none was told).
    pub fn mode(&self, pid: u32) -> PresentMode {
        let Some(list) = self.counted.get(&pid) else {
            return PresentMode::Unknown;
        };
        let mut counts: HashMap<PresentMode, (usize, f64)> = HashMap::new();
        for &(at, mode) in list.iter().filter(|(_, m)| *m != PresentMode::Unknown) {
            let c = counts.entry(mode).or_insert((0, at));
            c.0 += 1;
            c.1 = c.1.max(at);
        }
        counts
            .into_iter()
            .max_by(|a, b| {
                (a.1 .0, a.1 .1)
                    .partial_cmp(&(b.1 .0, b.1 .1))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map_or(PresentMode::Unknown, |(mode, _)| mode)
    }

    /// Of `pid`'s presents of the last second, how many told their mode,
    /// and how many there were.
    pub fn told(&self, pid: u32) -> (usize, usize) {
        self.counted.get(&pid).map_or((0, 0), |list| {
            let known = list
                .iter()
                .filter(|(_, m)| *m != PresentMode::Unknown)
                .count();
            (known, list.len())
        })
    }

    fn find(&mut self, id: u64) -> Option<&mut Present> {
        // Ids grow along the queue: a binary search finds it.
        let i = self.presents.binary_search_by_key(&id, |p| p.id).ok()?;
        self.presents.get_mut(i)
    }

    /// The present thread `tid` of process `pid` works on: the one it
    /// presented, or the one it took to the kernel. A thread with none
    /// (`bind`) takes the oldest of its process's presents that nothing
    /// has told of yet and no other thread took: a Direct3D 12 program
    /// presents on one thread and its runtime hands the present to the
    /// kernel on another (PresentMon's rule).
    fn on_thread(&mut self, pid: u32, tid: u32, bind: bool) -> Option<&mut Present> {
        let id = match self.by_thread.get(&tid).copied() {
            Some(id) => id,
            None if bind => {
                let p = self.presents.iter_mut().find(|p| {
                    p.pid == pid && p.driver.is_none() && p.mode == PresentMode::Unknown
                })?;
                p.driver = Some(tid);
                let id = p.id;
                self.by_thread.insert(tid, id);
                id
            }
            None => return None,
        };
        self.find(id)
    }

    fn by_sequence(&mut self, seq: u32) -> Option<&mut Present> {
        let id = self.by_seq.get(&seq).copied()?;
        self.find(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 60 presents of `pid` on thread `tid`, a frame apart, each followed
    /// by `then(i)`'s events; settled a second later.
    fn run(then: impl Fn(u32) -> Vec<Event>) -> Modes {
        let mut m = Modes::default();
        for i in 0..60u32 {
            let at = f64::from(i) * 16.7;
            m.event(at, Event::PresentStart { pid: 7, tid: 70 });
            for e in then(i) {
                m.event(at + 1.0, e);
            }
        }
        m.settle(60.0 * 16.7 + SETTLE_MS);
        m
    }

    fn key(i: u32) -> Key {
        (0xABC, u64::from(i), 1)
    }

    #[test]
    fn a_flip_model_window_the_compositor_takes_is_composed_flip() {
        let m = run(|i| {
            vec![
                Event::Surface {
                    pid: 7,
                    tid: 70,
                    key: key(i),
                },
                Event::InFrame {
                    key: key(i),
                    independent: false,
                },
            ]
        });
        assert_eq!(m.mode(7), PresentMode::ComposedFlip);
        assert!(m.mode(7).composed());
    }

    #[test]
    fn in_frame_with_independent_flip_is_independent_flip() {
        let m = run(|i| {
            vec![
                Event::Surface {
                    pid: 7,
                    tid: 70,
                    key: key(i),
                },
                Event::InFrame {
                    key: key(i),
                    independent: true,
                },
            ]
        });
        assert_eq!(m.mode(7), PresentMode::HardwareIndependentFlip);
        assert!(!m.mode(7).composed());
    }

    #[test]
    fn the_kernels_flip_events_make_it_independent_too() {
        let m = run(|i| {
            vec![
                Event::PresentHistory {
                    pid: 7,
                    tid: 70,
                    model: 9,
                },
                Event::Packet {
                    pid: 7,
                    tid: 70,
                    seq: 100 + i,
                },
                Event::MmioFlip { seq: 100 + i },
            ]
        });
        assert_eq!(m.mode(7), PresentMode::HardwareIndependentFlip);
        let m = run(|i| {
            vec![
                Event::Packet {
                    pid: 7,
                    tid: 70,
                    seq: 500 + i,
                },
                Event::IndependentFlip { seq: 500 + i },
            ]
        });
        assert_eq!(m.mode(7), PresentMode::HardwareIndependentFlip);
    }

    #[test]
    fn a_second_plane_makes_it_hardware_composed() {
        let m = run(|i| {
            vec![
                Event::Surface {
                    pid: 7,
                    tid: 70,
                    key: key(i),
                },
                Event::Packet {
                    pid: 7,
                    tid: 70,
                    seq: 900 + i,
                },
                Event::InFrame {
                    key: key(i),
                    independent: true,
                },
                Event::Planes {
                    seqs: vec![0, 900 + i],
                    multi: true,
                },
            ]
        });
        assert_eq!(m.mode(7), PresentMode::HardwareComposedIndependentFlip);
        // One plane: it stays independent flip.
        let m = run(|i| {
            vec![
                Event::Surface {
                    pid: 7,
                    tid: 70,
                    key: key(i),
                },
                Event::Packet {
                    pid: 7,
                    tid: 70,
                    seq: 900 + i,
                },
                Event::InFrame {
                    key: key(i),
                    independent: true,
                },
                Event::Planes {
                    seqs: vec![900 + i],
                    multi: false,
                },
            ]
        });
        assert_eq!(m.mode(7), PresentMode::HardwareIndependentFlip);
    }

    #[test]
    fn copies_and_legacy_flips() {
        let blit = |redirected| {
            move |_| {
                vec![Event::Blit {
                    pid: 7,
                    tid: 70,
                    redirected,
                }]
            }
        };
        assert_eq!(run(blit(false)).mode(7), PresentMode::HardwareLegacyCopy);
        assert_eq!(run(blit(true)).mode(7), PresentMode::ComposedCopyCpu);
        let m = run(|_| {
            vec![
                Event::Blit {
                    pid: 7,
                    tid: 70,
                    redirected: false,
                },
                Event::PresentHistory {
                    pid: 7,
                    tid: 70,
                    model: 3,
                },
            ]
        });
        assert_eq!(m.mode(7), PresentMode::ComposedCopyGpu);
        assert_eq!(
            run(|_| vec![Event::Flip { pid: 7, tid: 70 }]).mode(7),
            PresentMode::HardwareLegacyFlip
        );
    }

    #[test]
    fn gdi_and_composition_histories_say_nothing() {
        let m = run(|_| {
            vec![Event::PresentHistory {
                pid: 7,
                tid: 70,
                model: MODEL_GDI,
            }]
        });
        assert_eq!(m.mode(7), PresentMode::Unknown);
        let m = run(|_| {
            vec![Event::PresentHistory {
                pid: 7,
                tid: 70,
                model: MODEL_COMPOSITION,
            }]
        });
        assert_eq!(m.mode(7), PresentMode::Unknown);
    }

    #[test]
    fn the_mode_follows_the_last_second() {
        let mut m = Modes::default();
        // Two seconds composed, then two independent: the latest wins.
        for i in 0..240u32 {
            let at = f64::from(i) * 16.7;
            m.event(at, Event::PresentStart { pid: 7, tid: 70 });
            m.event(
                at,
                Event::Surface {
                    pid: 7,
                    tid: 70,
                    key: key(i),
                },
            );
            m.event(
                at + 2.0,
                Event::InFrame {
                    key: key(i),
                    independent: i >= 120,
                },
            );
            m.settle(at);
        }
        assert_eq!(m.mode(7), PresentMode::HardwareIndependentFlip);
        // Nothing for a while: forgotten.
        m.settle(240.0 * 16.7 + SETTLE_MS + SPAN_MS + 1.0);
        assert_eq!(m.mode(7), PresentMode::Unknown);
        assert!(m.by_thread.is_empty() && m.by_key.is_empty());
    }

    #[test]
    fn an_event_of_another_program_or_an_unknown_token_changes_nothing() {
        let m = run(|i| {
            vec![
                Event::Surface {
                    pid: 8,
                    tid: 71,
                    key: key(i),
                },
                Event::InFrame {
                    key: (1, 2, 3),
                    independent: true,
                },
                Event::MmioFlip { seq: 77 },
            ]
        });
        assert_eq!(m.mode(7), PresentMode::Unknown);
    }

    #[test]
    fn a_present_the_kernel_gets_from_another_thread_is_still_read() {
        // A Direct3D 12 program: it presents on thread 70; its runtime
        // hands each present to the kernel on thread 90 a frame later.
        // Windows 11 flips the buffer onto the screen's plane
        // (`MMIOFlipMultiPlaneOverlay_Info`): independent flip.
        let mut m = Modes::default();
        for i in 0..61u32 {
            let at = f64::from(i) * 8.3;
            if i < 60 {
                m.event(at, Event::PresentStart { pid: 7, tid: 70 });
            }
            if i == 0 {
                continue;
            }
            let (pid, tid, n) = (7, 90, i - 1);
            m.event(
                at + 1.0,
                Event::Surface {
                    pid,
                    tid,
                    key: key(n),
                },
            );
            m.event(at + 1.5, Event::PresentHistory { pid, tid, model: 2 });
            m.event(
                at + 2.0,
                Event::Packet {
                    pid,
                    tid,
                    seq: 1500 + n,
                },
            );
            m.event(
                at + 4.0,
                Event::MmioFlip {
                    seq: plane_submission((u64::from(1500 + n) << 32) | 1),
                },
            );
        }
        m.settle(61.0 * 8.3 + SETTLE_MS);
        assert_eq!(m.mode(7), PresentMode::HardwareIndependentFlip);
        assert_eq!(m.told(7), (60, 60));
        assert!(!m.by_thread.contains_key(&90), "the thread is let go");
    }

    #[test]
    fn a_flip_onto_a_plane_names_its_submission_in_the_upper_half() {
        // As this laptop's trace shows: the present submitted as 1503,
        // then `MMIOFlipMultiPlaneOverlay_Info` with 0x5DF00000001.
        assert_eq!(plane_submission(0x5DF_0000_0001), 1503);
    }

    #[test]
    fn what_did_not_tell_its_mode_is_counted_apart() {
        let mut m = Modes::default();
        for i in 0..60u32 {
            let at = f64::from(i) * 10.0;
            m.event(at, Event::PresentStart { pid: 7, tid: 70 });
            if i % 3 == 0 {
                m.event(
                    at + 1.0,
                    Event::Surface {
                        pid: 7,
                        tid: 70,
                        key: key(i),
                    },
                );
            }
        }
        m.settle(60.0 * 10.0 + SETTLE_MS);
        assert_eq!(m.mode(7), PresentMode::ComposedFlip);
        assert_eq!(m.told(7), (20, 60));
        assert_eq!(m.told(8), (0, 0));
    }

    #[test]
    fn presents_that_come_late_count_by_the_events_clock() {
        // Two seconds of a program's frames, each telling its mode; they
        // come two seconds after they happened (a buffer at a time).
        let frames = |m: &mut Modes| {
            for i in 0..120u32 {
                let at = f64::from(i) * 1_000.0 / 60.0;
                m.event(at, Event::PresentStart { pid: 7, tid: 70 });
                m.event(
                    at + 1.0,
                    Event::Surface {
                        pid: 7,
                        tid: 70,
                        key: key(i),
                    },
                );
            }
        };
        let latest = 119.0 * 1_000.0 / 60.0 + 1.0;
        let mut m = Modes::default();
        frames(&mut m);
        assert!((m.latest() - latest).abs() < 1e-9);
        // Settled at the hour they came, they are all forgotten.
        m.settle(latest + 2_000.0);
        assert_eq!(m.told(7), (0, 0));
        // By the events' own clock: the second before the last 300 ms.
        let mut m = Modes::default();
        frames(&mut m);
        m.settle_to_events();
        assert_eq!(m.mode(7), PresentMode::ComposedFlip);
        assert_eq!(m.told(7), (60, 60));
    }

    #[test]
    fn memory_stays_bounded() {
        let mut m = Modes::default();
        for i in 0..(MOST as u32 * 3) {
            m.event(0.0, Event::PresentStart { pid: i % 5, tid: i });
        }
        assert!(m.presents.len() <= MOST);
        assert!(m.by_thread.len() <= MOST);
    }

    #[test]
    fn a_program_that_presents_without_a_limit_keeps_its_mode() {
        // A game's menu at 20 000 frames a second: more presents are
        // followed at once than are kept.
        let mut m = Modes::default();
        for i in 0..30_000u32 {
            let at = f64::from(i) * 0.05;
            m.event(at, Event::PresentStart { pid: 7, tid: 70 });
            m.event(
                at,
                Event::Surface {
                    pid: 7,
                    tid: 70,
                    key: key(i),
                },
            );
        }
        assert_eq!(m.mode(7), PresentMode::ComposedFlip);
        m.settle_to_events();
        assert_eq!(m.mode(7), PresentMode::ComposedFlip);
        let (known, all) = m.told(7);
        assert!(known == all && all > 10_000, "{known} of {all}");
    }

    #[test]
    fn the_names_are_presentmons() {
        for v in 0..9 {
            let mode = PresentMode::from_u32(v);
            assert_eq!(mode as u32, if v <= 7 { v } else { 0 });
            assert!(!mode.name().is_empty());
        }
        assert_eq!(
            PresentMode::HardwareIndependentFlip.name(),
            "Hardware: Independent Flip"
        );
    }
}
