//! The processor's temperature and power, from the service to the app.
//!
//! They sit in registers only a driver may read. The PawnIO driver
//! ([`crate::cpu_sensors`]) opens for SYSTEM and administrators only, and
//! VANTA runs as neither, so the service reads them, once for each time a
//! reader asks, and publishes them in a block of their own. Nobody asks:
//! the driver is let go and nothing is read.
//!
//! The power is a whole number of watts, and no reading follows another
//! within half a second: a finer one, for every program of the computer,
//! would tell what the processor works on.

use crate::cpu_sensors::CpuReading;

/// Name of the shared memory block.
pub const MAPPING_NAME: &str = "Global\\VANTA-CPU";
/// The event a reader sets, once a second or every few, for as long as it
/// wants the processor's readings.
pub const WANTED_NAME: &str = "Global\\VANTA-CPU-Wanted";
/// The driver is let go this long after the event was last set.
pub const WANTED_FOR_MS: u32 = 8_000;
/// The least time between two readings.
pub const APART_MS: u64 = 500;
/// How old a reading may be and still be shown.
pub const FRESH_MS: u64 = 2_500;
/// How old one may be that answers the reader's own last question: it asks
/// again only after this long, or the PC slept in between.
pub const ANSWER_MS: u64 = 10_000;

/// How long the first reading is waited for.
const FIRST_MS: u64 = 400;

/// Marks a block written by this layout.
pub const MAGIC: u32 = 0x3155_4350; // "PCU1"

/// The shared memory block. `seq` is odd while the writer is changing it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub magic: u32,
    pub seq: u32,
    /// `GetTickCount64` when read.
    pub written_ms: u64,
    /// °C; not a number when the processor gave none.
    pub temp: f32,
    /// W, whole; not a number when the processor gave none.
    pub power: f32,
    /// Whether it slows itself for heat now: 0 not known, 1 no, 2 yes.
    pub hot: u32,
    pub _reserved: u32,
}

impl Block {
    /// `r`, read at `now` (ms, `GetTickCount64`).
    pub fn new(r: &CpuReading, now: u64) -> Self {
        let number = |v: Option<f64>| v.map_or(f32::NAN, |v| v as f32);
        Self {
            magic: MAGIC,
            seq: 0,
            written_ms: now,
            temp: number(r.temp),
            power: number(r.power.map(f64::round)),
            hot: r.hot.map_or(0, |h| 1 + u32::from(h)),
            _reserved: 0,
        }
    }

    /// The reading, while it is fresh at `now`, or is what came of a
    /// question asked at `asked`.
    pub fn reading(&self, now: u64, asked: Option<u64>) -> CpuReading {
        let answers = asked.is_some_and(|a| self.written_ms >= a);
        let old = now.saturating_sub(self.written_ms);
        if old > if answers { ANSWER_MS } else { FRESH_MS } {
            return CpuReading::default();
        }
        let number = |v: f32| v.is_finite().then(|| f64::from(v));
        CpuReading {
            temp: number(self.temp),
            power: number(self.power),
            hot: match self.hot {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            },
        }
    }
}

// SAFETY: `repr(C)`; `magic`, `seq` and `written_ms` first, as a `Head`;
// no padding (a test below), numbers only.
#[cfg(windows)]
#[allow(unsafe_code)]
unsafe impl crate::memory::Page for Block {
    const NAME: &'static str = MAPPING_NAME;
    const MAGIC: u32 = MAGIC;
}

/// The app's side.
#[cfg(windows)]
#[derive(Default)]
pub struct Reader {
    block: crate::memory::Reads<Block>,
    wanted: crate::memory::Ask,
    /// When it asked last.
    asked: Option<u64>,
}

#[cfg(windows)]
impl Reader {
    /// Asks for a reading and gives the one before it. The first is waited
    /// for a moment, as the service opens the driver for it.
    pub fn read(&mut self) -> CpuReading {
        let begins = crate::memory::tick();
        let asked = self.asked.replace(begins);
        let until = begins + FIRST_MS;
        let heard = self.wanted.set(WANTED_NAME);
        loop {
            let now = crate::memory::tick();
            let r = self
                .block
                .read()
                .map(|b| b.reading(now, asked))
                .unwrap_or_default();
            if r != CpuReading::default() || asked.is_some() || !heard || now >= until {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_has_no_hidden_padding() {
        assert_eq!(std::mem::size_of::<Block>(), 32);
    }

    #[test]
    fn a_reading_goes_through_the_block_while_it_is_fresh() {
        let r = CpuReading {
            temp: Some(61.5),
            power: Some(23.4),
            hot: Some(true),
        };
        let b = Block::new(&r, 10_000);
        let whole = CpuReading {
            power: Some(23.0),
            ..r
        };
        let nothing = CpuReading::default();
        assert_eq!(b.reading(10_000, None), whole);
        assert_eq!(b.reading(10_000 + FRESH_MS, None), whole);
        assert_eq!(b.reading(10_001 + FRESH_MS, None), nothing);
        // One that asks every five seconds hears what came of its last
        // question; another's is too old for it, and so is one from before
        // the PC slept.
        assert_eq!(b.reading(14_990, Some(9_990)), whole);
        assert_eq!(b.reading(14_990, Some(10_010)), nothing);
        assert_eq!(b.reading(10_001 + ANSWER_MS, Some(9_990)), nothing);
        let cool = CpuReading {
            hot: Some(false),
            ..r
        };
        assert_eq!(Block::new(&cool, 0).reading(0, None).hot, Some(false));
        // What the processor does not give stays not given.
        let none = CpuReading::default();
        assert_eq!(Block::new(&none, 5).reading(5, None), none);
    }

    /// Six readings a second apart, as the app takes them: `vanta-fps
    /// --console` (elevated) in another console, both with the same
    /// `VANTA_FPS_INSTANCE`.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs the service and the PawnIO driver; run by hand"]
    fn the_service_reads_this_processor() {
        let mut reader = Reader::default();
        for _ in 0..6 {
            let from = std::time::Instant::now();
            let r = reader.read();
            println!("{r:?} in {:.1} ms", from.elapsed().as_secs_f64() * 1e3);
            assert!(r.temp.is_some());
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
}
