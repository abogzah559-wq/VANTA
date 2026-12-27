//! The microphone's sound (`06`): what is done to it ([`chain`], a stage a
//! module), and the page of memory through which the app and the effect in
//! Windows' audio engine (`vanta_apo.dll`) know of each other ([`link`]).
//! No Windows types here.
//!
//! The sound is blocks of interleaved frames of 32-bit floats, one channel
//! or two, 1.0 the loudest. What handles a block takes no memory, waits for
//! nothing and cannot fail: Windows calls it from a thread that has a
//! hundredth of a second for it.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod aside;
pub mod biquad;
pub mod chain;
pub mod dynamics;
pub mod eq;
pub mod fft;
pub mod keeper;
pub mod level;
pub mod limiter;
pub mod link;
#[cfg(test)]
mod listening;
pub mod loudness;
pub mod post;
pub mod quiet;
pub mod rates;
pub mod rumble;
pub mod seated;
pub mod settings;
pub mod spectrum;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod treble;
pub mod wav;
