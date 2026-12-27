//! The parametric equaliser (`06` M3): eight bands, each any of the six
//! shapes, and the settings it comes with.

use crate::biquad::{Biquad, Coefficients, Shape};
use crate::level::within;

pub const BANDS: usize = 8;
/// As far as a band goes either way, decibels.
pub const MOST: f32 = 18.0;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Band {
    pub on: bool,
    pub shape: Shape,
    pub hz: f32,
    pub q: f32,
    pub db: f32,
}

impl Band {
    pub const OFF: Band = Band {
        on: false,
        shape: Shape::Bell,
        hz: 1000.0,
        q: 1.0,
        db: 0.0,
    };

    const fn new(shape: Shape, hz: f32, q: f32, db: f32) -> Band {
        Band {
            on: true,
            shape,
            hz,
            q,
            db,
        }
    }

    /// Whether it changes anything.
    pub fn works(&self) -> bool {
        let flat = matches!(self.shape, Shape::Bell | Shape::LowShelf | Shape::HighShelf)
            && self.db == 0.0;
        self.on && !flat
    }

    pub fn coefficients(&self, rate: f32) -> Coefficients {
        if !self.works() {
            return Coefficients::THROUGH;
        }
        Coefficients::new(
            self.shape,
            f64::from(rate),
            f64::from(within(self.hz, 20.0, 20_000.0, 1000.0)),
            f64::from(within(self.q, 0.1, 18.0, 1.0)),
            f64::from(within(self.db, -MOST, MOST, 0.0)),
        )
    }
}

pub type Bands = [Band; BANDS];

/// What the bands together do to a tone of `hz`, decibels: the page's curve.
pub fn curve(bands: &Bands, rate: f32, hz: f32) -> f32 {
    let at = |b: &Band| {
        b.coefficients(rate)
            .decibels_at(f64::from(rate), f64::from(hz))
    };
    bands.iter().map(at).sum::<f64>() as f32
}

/// Where the bands that are off stand.
const PLACES: [f32; BANDS] = [60.0, 150.0, 400.0, 1000.0, 2000.0, 4000.0, 8000.0, 14_000.0];

/// The settings it comes with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Preset {
    Flat,
    WarmVoice,
    Broadcast,
    Clarity,
    DeBox,
    Podcast,
    HeadsetFix,
    ThinMicRescue,
}

impl Preset {
    pub const ALL: [Preset; 8] = [
        Preset::Flat,
        Preset::WarmVoice,
        Preset::Broadcast,
        Preset::Clarity,
        Preset::DeBox,
        Preset::Podcast,
        Preset::HeadsetFix,
        Preset::ThinMicRescue,
    ];

    /// Its bands, each `much` times as strong as they come.
    pub fn scaled(self, much: f32) -> Bands {
        self.bands().map(|b| Band {
            db: within(b.db * much, -MOST, MOST, 0.0),
            ..b
        })
    }

    pub fn bands(self) -> Bands {
        use Shape::{Bell, HighShelf, LowShelf};
        let some: &[Band] = match self {
            Preset::Flat => &[],
            Preset::WarmVoice => &[
                Band::new(LowShelf, 180.0, 0.7, 3.0),
                Band::new(Bell, 420.0, 1.0, -1.5),
                Band::new(HighShelf, 7500.0, 0.7, -1.5),
            ],
            Preset::Broadcast => &[
                Band::new(LowShelf, 120.0, 0.7, 3.5),
                Band::new(Bell, 350.0, 1.1, -3.0),
                Band::new(Bell, 3200.0, 0.9, 3.0),
                Band::new(HighShelf, 9000.0, 0.7, 2.0),
            ],
            Preset::Clarity => &[
                Band::new(Bell, 280.0, 1.0, -2.5),
                Band::new(Bell, 3500.0, 0.8, 3.5),
                Band::new(HighShelf, 8000.0, 0.7, 2.5),
            ],
            Preset::DeBox => &[
                Band::new(Bell, 480.0, 1.4, -5.0),
                Band::new(Bell, 900.0, 1.6, -2.0),
                Band::new(Bell, 2800.0, 1.0, 1.5),
            ],
            Preset::Podcast => &[
                Band::new(LowShelf, 140.0, 0.7, 2.0),
                Band::new(Bell, 320.0, 1.0, -2.5),
                Band::new(Bell, 4200.0, 0.9, 2.0),
                Band::new(HighShelf, 10_000.0, 0.7, 1.5),
            ],
            // A headset's small capsule: little below, a hard edge above.
            Preset::HeadsetFix => &[
                Band::new(LowShelf, 200.0, 0.7, 4.0),
                Band::new(Bell, 1100.0, 1.2, -2.5),
                Band::new(Bell, 4800.0, 2.0, -3.0),
                Band::new(HighShelf, 9000.0, 0.7, 2.0),
            ],
            Preset::ThinMicRescue => &[
                Band::new(LowShelf, 260.0, 0.7, 6.0),
                Band::new(Bell, 1600.0, 0.9, -2.0),
                Band::new(HighShelf, 6500.0, 0.7, -2.5),
            ],
        };
        // The others wait where they are easily taken.
        let mut out = PLACES.map(|hz| Band { hz, ..Band::OFF });
        out[..some.len()].copy_from_slice(some);
        out
    }
}

/// The equaliser at work.
#[derive(Debug, Clone)]
pub struct Equaliser {
    rate: f32,
    filters: [Biquad; BANDS],
}

impl Equaliser {
    pub fn new(rate: f32, bands: &Bands) -> Equaliser {
        Equaliser {
            rate,
            filters: std::array::from_fn(|i| Biquad::new(bands[i].coefficients(rate))),
        }
    }

    /// Becomes `bands` over `frames`.
    pub fn go(&mut self, bands: &Bands, frames: u32) {
        for (filter, band) in self.filters.iter_mut().zip(bands) {
            filter.go(band.coefficients(self.rate), frames);
        }
    }

    pub fn block(&mut self, sound: &mut [f32], channels: usize) {
        for filter in &mut self.filters {
            filter.block(sound, channels);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_band_gives_its_gain_at_its_middle_and_the_curve_adds_them() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            let mut bands = [Band::OFF; BANDS];
            bands[0] = Band::new(Shape::Bell, 1000.0, 2.0, 6.0);
            assert!((curve(&bands, rate, 1000.0) - 6.0).abs() < 0.1);
            bands[1] = Band::new(Shape::Bell, 1000.0, 2.0, -4.0);
            assert!((curve(&bands, rate, 1000.0) - 2.0).abs() < 0.1);
        }
    }

    #[test]
    fn the_flat_one_changes_no_sample() {
        let mut eq = Equaliser::new(48_000.0, &Preset::Flat.bands());
        let raw: Vec<f32> = (0..960).map(|n| (n as f32 * 0.1).sin()).collect();
        let mut sound = raw.clone();
        eq.block(&mut sound, 2);
        assert_eq!(sound, raw);
    }

    #[test]
    fn every_preset_stays_within_what_a_voice_bears() {
        for p in Preset::ALL {
            let bands = p.bands();
            for i in 0..200 {
                let hz = 20.0 * 1000f32.powf(i as f32 / 199.0);
                let db = curve(&bands, 48_000.0, hz);
                assert!(db.abs() < 8.0, "{p:?} {hz}: {db}");
            }
        }
    }
}
