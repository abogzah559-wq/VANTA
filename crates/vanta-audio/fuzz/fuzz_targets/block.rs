//! Whatever comes from the microphone, the app and the page they share.
#![no_main]

#[path = "../../tests/any/mod.rs"]
mod any;

libfuzzer_sys::fuzz_target!(|data: &[u8]| any::run(data));
