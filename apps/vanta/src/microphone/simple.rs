//! One slider for each thing that is done to the voice (`06` M5, "Simple"):
//! 0 leaves it alone, 50 is as it comes, 100 the most. The settings behind
//! them are the same the page shows one by one; a slider reads what they
//! are now, however they came to be.

use vanta_audio::biquad::Shape;
use vanta_audio::eq::Preset;
use vanta_audio::settings::{Engine, Settings};

use super::sound::Kept;

/// The five sliders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slide {
    Noise,
    Gate,
    Clarity,
    Even,
    /// Decibels, not a share.
    Output,
}

/// The gate opens at this level for 0, and a slider's step more for each.
const GATE: (f32, f32) = (-70.0, 0.45);
const COMPRESSOR: (f32, f32) = (-12.0, -0.24);
const RATIO: (f32, f32) = (1.5, 0.03);
/// So much air for each step.
const AIR: f32 = 1.0 / 250.0;

fn at((from, step): (f32, f32), v: f32) -> f32 {
    from + step * v
}

/// Where a level stands on its slider; one that is on is never at 0.
fn back((from, step): (f32, f32), level: f32) -> f64 {
    f64::from(((level - from) / step).round().clamp(1.0, 100.0))
}

impl Slide {
    pub const ALL: [Slide; 5] = [
        Slide::Noise,
        Slide::Gate,
        Slide::Clarity,
        Slide::Even,
        Slide::Output,
    ];

    pub fn get(self, kept: &Kept) -> f64 {
        let s = &kept.sound;
        match self {
            Slide::Noise if s.engine == Engine::Off => 0.0,
            Slide::Noise => f64::from((s.strength * 100.0).round().max(1.0)),
            Slide::Gate if !s.gate.on => 0.0,
            Slide::Gate => back(GATE, s.gate.threshold),
            Slide::Clarity if s.air > 0.0 => back((0.0, AIR), s.air),
            // Bands without air, drawn by hand.
            Slide::Clarity => 0.0,
            Slide::Even if !s.compressor.on => 0.0,
            Slide::Even => back(COMPRESSOR, s.compressor.threshold),
            Slide::Output => f64::from(s.output),
        }
    }

    pub fn set(self, kept: &mut Kept, v: f64) {
        let v = v as f32;
        let s = &mut kept.sound;
        match self {
            Slide::Noise => {
                if v <= 0.0 {
                    s.engine = Engine::Off;
                } else {
                    if s.engine == Engine::Off {
                        s.engine = Settings::default().engine;
                    }
                    s.strength = v / 100.0;
                }
            }
            Slide::Gate => {
                s.gate.on = v > 0.0;
                if s.gate.on {
                    s.gate.threshold = at(GATE, v);
                }
            }
            Slide::Clarity => {
                s.air = v * AIR;
                // What was drawn by hand stays as it was drawn.
                if let Some(preset) = kept.preset {
                    s.eq = v > 0.0 && preset != Preset::Flat;
                    s.bands = preset.scaled(v / 50.0);
                }
            }
            Slide::Even => {
                s.compressor.on = v > 0.0;
                if s.compressor.on {
                    s.compressor.threshold = at(COMPRESSOR, v);
                    s.compressor.ratio = at(RATIO, v);
                }
            }
            Slide::Output => s.output = v,
        }
    }
}

/// Another preset for the equaliser, as strong as the clarity slider says;
/// at 0, as it comes.
pub fn take(kept: &mut Kept, preset: Preset) {
    kept.preset = Some(preset);
    let much = match Slide::Clarity.get(kept) {
        v if v > 0.0 => v as f32 / 50.0,
        _ => 1.0,
    };
    kept.sound.bands = preset.scaled(much);
    kept.sound.eq = preset != Preset::Flat;
}

/// A band of the equaliser moved by hand.
pub fn draw(kept: &mut Kept, band: usize, hz: f32, db: f32) {
    kept.preset = None;
    kept.sound.eq = true;
    if let Some(b) = kept.sound.bands.get_mut(band) {
        b.on = true;
        b.hz = hz;
        if matches!(b.shape, Shape::Bell | Shape::LowShelf | Shape::HighShelf) {
            b.db = db;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_audio::settings::Profile;

    #[test]
    fn a_slider_stands_where_it_was_put() {
        for slide in Slide::ALL {
            let mut kept = Kept::from(Profile::Chat);
            let (least, most) = match slide {
                Slide::Output => (-24, 24),
                _ => (0, 100),
            };
            for v in least..=most {
                let v = f64::from(v);
                kept.change(|k| slide.set(k, v));
                assert_eq!(slide.get(&kept), v, "{slide:?}");
            }
        }
    }

    #[test]
    fn fifty_is_as_it_comes() {
        let mut kept = Kept::from(Profile::Streaming);
        assert_eq!(Slide::Clarity.get(&kept), 50.0);
        assert_eq!(Slide::Even.get(&kept), 50.0);
        let bands = kept.sound.bands;
        Slide::Clarity.set(&mut kept, 50.0);
        assert_eq!(kept.sound.bands, bands);
        let chat = Profile::Chat.settings().compressor;
        let mut kept = Kept::from(Profile::Chat);
        Slide::Even.set(&mut kept, 50.0);
        assert_eq!(kept.sound.compressor, chat);
    }

    #[test]
    fn what_was_drawn_by_hand_is_not_drawn_over() {
        let mut kept = Kept::from(Profile::Streaming);
        kept.change(|k| draw(k, 2, 3000.0, 6.0));
        assert_eq!((kept.profile, kept.preset), (None, None));
        let bands = kept.sound.bands;
        assert_eq!((bands[2].hz, bands[2].db), (3000.0, 6.0));
        kept.change(|k| Slide::Clarity.set(k, 90.0));
        assert_eq!(kept.sound.bands, bands);
        assert!(kept.sound.eq);
        kept.change(|k| take(k, Preset::Podcast));
        assert_eq!(kept.preset, Some(Preset::Podcast));
        assert_ne!(kept.sound.bands, bands);
        kept.change(|k| take(k, Preset::Flat));
        assert!(!kept.sound.eq);
    }
}
