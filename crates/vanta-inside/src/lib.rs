//! Capture from inside a game (`05` C7): what the recorder and the library
//! in the game (`vanta_hook.dll`) share, and the games VANTA never enters.
//!
//! Built only with the feature `game-hook`, which is off; and then used only
//! for a game the user chose, after being told what it may cost.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod page;
pub mod refuse;
