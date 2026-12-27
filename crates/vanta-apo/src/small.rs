//! Numbers too small to hear are taken as nothing while a block is
//! handled (`06` M2): the processor is a hundred times slower with them, and
//! a filter that fades out makes nothing else. The audio engine's thread
//! has its own way back afterwards.

#[cfg(target_arch = "x86_64")]
use std::arch::asm;

/// Flush to zero, and denormals are zero.
const FLUSH: u32 = 0x8040;

/// As long as this lives, on this thread.
pub struct Small {
    #[cfg(target_arch = "x86_64")]
    before: u32,
}

#[cfg(target_arch = "x86_64")]
impl Small {
    pub fn flushed() -> Small {
        let mut before = 0u32;
        // SAFETY: reads the thread's own register for floats, and writes it
        // with two more of its bits.
        unsafe {
            asm!("stmxcsr [{}]", in(reg) &mut before, options(nostack));
            let flushed = before | FLUSH;
            asm!("ldmxcsr [{}]", in(reg) &flushed, options(nostack));
        }
        Small { before }
    }
}

#[cfg(target_arch = "x86_64")]
impl Drop for Small {
    fn drop(&mut self) {
        // SAFETY: the register as it was.
        unsafe { asm!("ldmxcsr [{}]", in(reg) &self.before, options(nostack)) };
    }
}

#[cfg(not(target_arch = "x86_64"))]
impl Small {
    pub fn flushed() -> Small {
        let _ = FLUSH;
        Small {}
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use std::hint::black_box;

    #[test]
    fn small_numbers_are_nothing_only_meanwhile() {
        let half = |x: f32| black_box(x) * black_box(0.5);
        let least = f32::MIN_POSITIVE;
        assert!(half(least) > 0.0);
        {
            let _small = Small::flushed();
            assert_eq!(half(least), 0.0);
        }
        assert!(half(least) > 0.0);
    }
}
