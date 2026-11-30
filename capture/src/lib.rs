//! Instant replay, recording and screenshots for 3zT Rig.
//!
//! The library is the part that runs anywhere (the MP4 writer, the replay
//! buffer, names, the app ↔ capture messages); the Windows part grabs the
//! screen and sound and encodes them on the graphics card. The binary
//! `3zt-rig-capture` runs it in its own process, started by the app.

pub mod mp4;
pub mod names;
pub mod protocol;
pub mod ring;
#[cfg(windows)]
pub mod win;
