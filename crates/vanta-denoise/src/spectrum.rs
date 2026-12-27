//! Sound as DeepFilterNet's spectra and back: windows of two hops, each
//! half over the one before.

use std::f64::consts::FRAC_PI_2;
use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, FftError, RealFftPlanner, RealToComplex};
use vanta_audio::aside::HOP;

pub const WINDOW: usize = 2 * HOP;
/// The parts of a spectrum.
pub const PARTS: usize = HOP + 1;

pub type Spectrum = [Complex32; PARTS];

pub const NOTHING: Spectrum = [Complex32 { re: 0.0, im: 0.0 }; PARTS];

pub struct Transform {
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    work: Vec<f32>,
    scratch: Vec<Complex32>,
    /// The hop before, and what the last window leaves for the next hop.
    before: [f32; HOP],
    rest: [f32; HOP],
}

impl Transform {
    pub fn new() -> Transform {
        let mut plan = RealFftPlanner::<f32>::new();
        let there = plan.plan_fft_forward(WINDOW);
        let back = plan.plan_fft_inverse(WINDOW);
        let scratch = there.get_scratch_len().max(back.get_scratch_len());
        // Vorbis' window: with half of it over the next, twice through it
        // the sound is as it was.
        let window = (0..WINDOW).map(|i| {
            let sin = (FRAC_PI_2 * (i as f64 + 0.5) / HOP as f64).sin();
            (FRAC_PI_2 * sin * sin).sin() as f32
        });
        Transform {
            window: window.collect(),
            work: vec![0.0; WINDOW],
            scratch: vec![Complex32::default(); scratch],
            there,
            back,
            before: [0.0; HOP],
            rest: [0.0; HOP],
        }
    }

    /// The spectrum of the hop before and this one.
    pub fn of(&mut self, sound: &[f32; HOP], out: &mut Spectrum) -> Result<(), FftError> {
        let both = self.before.iter().chain(sound);
        for ((w, s), much) in self.work.iter_mut().zip(both).zip(&self.window) {
            *w = s * much;
        }
        self.before = *sound;
        self.there
            .process_with_scratch(&mut self.work, out, &mut self.scratch)?;
        // As the model was taught: the whole of the measure on this side.
        out.iter_mut().for_each(|c| *c /= WINDOW as f32);
        Ok(())
    }

    /// The hop that is whole with `spectrum`, a hop late; it is spoilt.
    pub fn sound(&mut self, spectrum: &mut Spectrum, out: &mut [f32; HOP]) -> Result<(), FftError> {
        // The first and the last part of a real sound's have no angle.
        spectrum[0].im = 0.0;
        spectrum[PARTS - 1].im = 0.0;
        self.back
            .process_with_scratch(spectrum, &mut self.work, &mut self.scratch)?;
        for (w, much) in self.work.iter_mut().zip(&self.window) {
            *w *= much;
        }
        let (first, second) = self.work.split_at(HOP);
        for ((out, new), rest) in out.iter_mut().zip(first).zip(&self.rest) {
            *out = new + rest;
        }
        self.rest.copy_from_slice(second);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_comes_back_as_it_was_a_hop_later() {
        let sound: Vec<f32> = (0..HOP * 20)
            .map(|i| (i as f32 * 0.07).sin() * 0.4 + (i as f32 * 1.3).sin() * 0.1)
            .collect();
        let mut transform = Transform::new();
        let mut out = Vec::new();
        for hop in sound.as_chunks::<HOP>().0 {
            let (mut spectrum, mut back) = (NOTHING, [0.0; HOP]);
            transform.of(hop, &mut spectrum).unwrap();
            transform.sound(&mut spectrum, &mut back).unwrap();
            out.extend(back);
        }
        for (o, s) in out[HOP..].iter().zip(&sound) {
            assert!((o - s).abs() < 1e-5, "{o} {s}");
        }
    }
}
