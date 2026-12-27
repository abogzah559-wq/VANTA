//! The light engine: RNNoise, as `nnnoiseless` does it.
//!
//! An even hiss, as a microphone has of its own, it takes for a voice and
//! leaves. So the engine without a model goes before it, a little way: it
//! knows an even noise best and holds nothing back. Somebody speaks when
//! both say so.

use nnnoiseless::DenoiseState;
use vanta_audio::aside::{Engine, HOP, RATE};
use vanta_audio::quiet::{Quieting, BANDS};

/// It takes samples as 16-bit sound has them.
const FULL: f32 = 32_768.0;

/// As far down as the even noise goes before it, decibels: enough for the
/// model to know it for one. More takes from the voice.
const BEFORE: f32 = 10.0;

pub struct Light {
    even: Quieting,
    state: Box<DenoiseState<'static>>,
    sound: [f32; HOP],
}

impl Light {
    pub fn new() -> Light {
        let mut even = Quieting::new(RATE as f32, 1);
        even.set(BEFORE, &[0.0; BANDS]);
        Light {
            even,
            // It makes its tables now, on the thread that may.
            state: DenoiseState::new(),
            sound: [0.0; HOP],
        }
    }
}

impl Engine for Light {
    fn delay(&self) -> usize {
        HOP
    }

    fn hop(&mut self, sound: &[f32; HOP], clean: &mut [f32; HOP]) -> f32 {
        self.sound = *sound;
        self.even.block(&mut self.sound, 1);
        self.sound.iter_mut().for_each(|s| *s *= FULL);
        let voice = self.state.process_frame(clean, &self.sound);
        clean.iter_mut().for_each(|s| *s /= FULL);
        voice.min(self.even.voice())
    }
}

const _: () = assert!(HOP == DenoiseState::FRAME_SIZE);
