//! How the device is doing (`07` P7): what the Device health page shows,
//! read on demand. Each part parses what Windows and the hardware give in
//! plain functions, tested here; the reading itself is Windows only.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod battery;
pub mod cleanup;
pub mod drivers;
pub mod drives;
pub mod integrity;
pub mod memory;
pub mod network;
#[cfg(windows)]
#[allow(unsafe_code)]
mod pdh;
pub mod score;
pub mod startup;
pub mod thermal;
