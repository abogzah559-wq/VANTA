//! The models that take noise away (`06` M3): each a
//! [`vanta_audio::aside::Engine`]. The neural one is worked on a thread of
//! its own; the light one takes a hundredth of its time and no memory, and
//! works where the sound comes.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod bands;
mod deepfilter;
mod light;
mod spectrum;

use vanta_audio::keeper::Made;
use vanta_audio::settings::Engine;

/// The model an engine is; none: it is none, or it could not be made, and
/// the engine without a model does its work.
pub fn make(engine: Engine) -> Option<Made> {
    match engine {
        // What it is made of is in the program: only a PC without memory
        // cannot make it.
        Engine::Neural => Some(Made::Aside(Box::new(deepfilter::DeepFilter::new().ok()?))),
        Engine::Light => Some(Made::Here(Box::new(light::Light::new()))),
        Engine::Off | Engine::Classic => None,
    }
}
