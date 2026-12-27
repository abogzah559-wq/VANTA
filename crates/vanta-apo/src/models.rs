//! The models that take noise away (`06` M3).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice;

use vanta_audio::keeper::{at_once, Kind};
use vanta_audio::link::SHAPE;
use vanta_audio::settings::{Settings, WORDS};

use crate::small::Small;

pub use vanta_denoise::make;

/// The most channels, and the rates, of a take.
const CHANNELS: std::ops::RangeInclusive<u32> = 1..=2;
const RATES: std::ops::RangeInclusive<u32> = 8_000..=384_000;

/// A take the app recorded as the effect makes it, for "Record and
/// compare": the models are in this library alone. `count` samples of
/// interleaved frames, changed where they are; `shape`: [`SHAPE`], how the
/// settings lie. 1: done; 0: not, and the samples are as they were.
///
/// # Safety
/// `settings` are [`WORDS`] words, `samples` are `count`, and nobody else
/// touches either meanwhile.
#[no_mangle]
pub unsafe extern "system" fn VantaMicrophoneTake(
    shape: u32,
    settings: *const u32,
    rate: u32,
    channels: u32,
    samples: *mut f32,
    count: usize,
) -> i32 {
    let fits = shape == SHAPE && CHANNELS.contains(&channels) && RATES.contains(&rate);
    if !fits || settings.is_null() || samples.is_null() || !count.is_multiple_of(channels as usize)
    {
        return 0;
    }
    // SAFETY: as the caller promises.
    let (words, sound) = unsafe {
        let words = settings.cast::<[u32; WORDS]>().read_unaligned();
        (words, slice::from_raw_parts_mut(samples, count))
    };
    let kind = Kind {
        rate: rate as usize,
        channels: channels as usize,
        block: rate as usize / 100,
    };
    let done = catch_unwind(AssertUnwindSafe(|| {
        let _small = Small::flushed();
        let mut out = sound.to_vec();
        at_once(kind, Settings::from_words(&words), make, &mut out);
        out
    }));
    match done {
        Ok(out) if out.len() == sound.len() => {
            sound.copy_from_slice(&out);
            1
        }
        _ => 0,
    }
}
