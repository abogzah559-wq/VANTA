//! Instant replay, recording and screenshots for VANTA.
//!
//! The library is the part that runs anywhere (the MP4 writer, the replay
//! buffer, names, the app ↔ capture messages); the Windows part grabs the
//! screen and sound and encodes them on the graphics card. The binary
//! `vanta-capture` runs it in its own process, started by the app.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod check;
pub mod codec;
pub mod film;
pub mod gate;
pub mod light;
pub mod listen;
pub mod mkv;
pub mod movie;
pub mod mp4;
pub mod names;
pub mod over;
pub mod pace;
pub mod proof;
pub mod protocol;
pub mod resize;
pub mod ring;
pub mod shelf;
pub mod shot;
pub mod sound;
pub mod source;
pub mod stream;
pub mod turns;
#[cfg(windows)]
pub mod win;
