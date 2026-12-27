//! What the user chose for the microphone's sound (`06` M3), and how it
//! goes to the effect: as numbers in a page of memory. The effect believes
//! none of them: each is brought into its range as it is read.

use serde::{Deserialize, Serialize};

use crate::biquad::Shape;
use crate::dynamics::{Compressor, Gate};
use crate::eq::{Band, Bands, Preset, BANDS};
use crate::quiet::Room;
use crate::rumble::Cut;
use crate::treble::Soft;

/// The words it takes, with room for more.
pub const WORDS: usize = 160;
pub type Words = [u32; WORDS];

/// What takes the noise away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    Off,
    Neural,
    Light,
    Classic,
}

impl Engine {
    const ALL: [Engine; 4] = [Engine::Off, Engine::Neural, Engine::Light, Engine::Classic];
}

/// All that is chosen for one microphone's sound. A file with less in it
/// has the rest as it comes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Off: the sound as the microphone gives it.
    pub on: bool,
    /// Decibels, -24 to 24.
    pub trim: f32,
    pub cut: Cut,
    pub hum: bool,
    pub engine: Engine,
    /// 0 to 1.
    pub strength: f32,
    /// A little of the noise stays, so that the voice keeps its edges.
    pub natural: bool,
    /// The room's own noise; zeroes: not learned.
    pub room: Room,
    /// Against clicks, 0 (off) to 1.
    pub clicks: f32,
    pub gate: Gate,
    pub soft: Soft,
    pub eq: bool,
    pub bands: Bands,
    pub compressor: Compressor,
    /// 0 (off) to 1.
    pub air: f32,
    /// The limiter's, decibels (true peak).
    pub ceiling: f32,
    /// Decibels, -24 to 24.
    pub output: f32,
}

/// The settings it comes with; "Custom" is whatever the user made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Profile {
    Chat,
    Streaming,
    QuietRoom,
    NoisyRoom,
}

impl Profile {
    pub const ALL: [Profile; 4] = [
        Profile::Chat,
        Profile::Streaming,
        Profile::QuietRoom,
        Profile::NoisyRoom,
    ];

    pub fn settings(self) -> Settings {
        let chat = Settings {
            on: true,
            trim: 0.0,
            cut: Cut::default(),
            hum: false,
            engine: Engine::Neural,
            strength: 0.6,
            natural: true,
            room: [0.0; crate::quiet::BANDS],
            // Somebody who plays types: a noise engine alone leaves the keys
            // under a voice.
            clicks: 0.7,
            gate: Gate::default(),
            soft: Soft::default(),
            eq: false,
            bands: Preset::Flat.bands(),
            compressor: Compressor::default(),
            air: 0.0,
            ceiling: -1.0,
            output: 0.0,
        };
        match self {
            Profile::Chat => chat,
            Profile::Streaming => Settings {
                strength: 0.7,
                soft: Soft {
                    on: true,
                    ..Soft::default()
                },
                eq: true,
                bands: Preset::Broadcast.bands(),
                compressor: Compressor {
                    ratio: 4.0,
                    ..Compressor::default()
                },
                air: 0.2,
                ..chat
            },
            Profile::QuietRoom => Settings {
                strength: 0.25,
                clicks: 0.0,
                gate: Gate {
                    on: false,
                    ..Gate::default()
                },
                ..chat
            },
            Profile::NoisyRoom => Settings {
                strength: 0.9,
                natural: false,
                cut: Cut {
                    hz: 100.0,
                    steep: true,
                    ..Cut::default()
                },
                gate: Gate {
                    ratio: Some(3.0),
                    ..Gate::default()
                },
                ..chat
            },
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Profile::Chat.settings()
    }
}

/// One direction or the other: every field is named once.
trait Way {
    fn word(&mut self, word: &mut u32);

    fn number(&mut self, v: &mut f32, least: f32, most: f32) {
        let mut word = v.to_bits();
        self.word(&mut word);
        // What is no number leaves what was there.
        *v = crate::level::within(f32::from_bits(word), least, most, *v);
    }

    fn flag(&mut self, v: &mut bool) {
        let mut word = u32::from(*v);
        self.word(&mut word);
        *v = word != 0;
    }

    fn one<T: Copy + PartialEq>(&mut self, v: &mut T, of: &[T]) {
        let mut word = of.iter().position(|o| o == v).unwrap_or(0) as u32;
        self.word(&mut word);
        *v = of.get(word as usize).copied().unwrap_or(*v);
    }
}

struct Out<'a> {
    words: &'a mut Words,
    at: usize,
}

impl Way for Out<'_> {
    fn word(&mut self, word: &mut u32) {
        self.words[self.at] = *word;
        self.at += 1;
    }
}

struct In<'a> {
    words: &'a Words,
    at: usize,
}

impl Way for In<'_> {
    fn word(&mut self, word: &mut u32) {
        *word = self.words[self.at];
        self.at += 1;
    }
}

const SHAPES: [Shape; 6] = [
    Shape::Bell,
    Shape::LowShelf,
    Shape::HighShelf,
    Shape::LowPass,
    Shape::HighPass,
    Shape::Notch,
];

fn band(w: &mut impl Way, b: &mut Band) {
    w.flag(&mut b.on);
    w.one(&mut b.shape, &SHAPES);
    w.number(&mut b.hz, 20.0, 20_000.0);
    w.number(&mut b.q, 0.1, 18.0);
    w.number(&mut b.db, -crate::eq::MOST, crate::eq::MOST);
}

impl Settings {
    /// The microphone's own sound: nobody asked for anything.
    pub const RAW: Settings = Settings {
        on: false,
        trim: 0.0,
        cut: Cut {
            on: false,
            hz: 80.0,
            steep: false,
        },
        hum: false,
        engine: Engine::Off,
        strength: 0.0,
        natural: false,
        room: [0.0; crate::quiet::BANDS],
        clicks: 0.0,
        gate: Gate {
            on: false,
            threshold: -45.0,
            ratio: Some(2.0),
            attack: 3.0,
            hold: 150.0,
            release: 180.0,
            smart: false,
        },
        soft: Soft {
            on: false,
            threshold: -32.0,
            range: 6.0,
        },
        eq: false,
        bands: [Band::OFF; BANDS],
        compressor: Compressor {
            on: false,
            threshold: -24.0,
            ratio: 3.0,
            knee: 9.0,
            attack: 8.0,
            release: 160.0,
            auto_release: true,
            make_up: 0.0,
            auto_make_up: true,
            mix: 1.0,
            rms: true,
            side_cut: 90.0,
        },
        air: 0.0,
        ceiling: -1.0,
        output: 0.0,
    };

    fn pass(&mut self, w: &mut impl Way) {
        w.flag(&mut self.on);
        w.number(&mut self.trim, -24.0, 24.0);
        w.flag(&mut self.cut.on);
        w.number(&mut self.cut.hz, 40.0, 200.0);
        w.flag(&mut self.cut.steep);
        w.flag(&mut self.hum);
        w.one(&mut self.engine, &Engine::ALL);
        w.number(&mut self.strength, 0.0, 1.0);
        w.flag(&mut self.natural);
        for r in &mut self.room {
            w.number(r, 0.0, 1.0);
        }
        w.number(&mut self.clicks, 0.0, 1.0);

        let g = &mut self.gate;
        w.flag(&mut g.on);
        w.number(&mut g.threshold, -80.0, 0.0);
        // A hard gate has no ratio: 0 stands for it.
        let mut ratio = g.ratio.unwrap_or(0.0);
        w.number(&mut ratio, 0.0, 4.0);
        g.ratio = (ratio > 0.0).then_some(ratio.max(1.5));
        w.number(&mut g.attack, 1.0, 50.0);
        w.number(&mut g.hold, 0.0, 500.0);
        w.number(&mut g.release, 20.0, 1000.0);
        w.flag(&mut g.smart);

        w.flag(&mut self.soft.on);
        w.number(&mut self.soft.threshold, -60.0, 0.0);
        w.number(&mut self.soft.range, 0.0, 12.0);

        w.flag(&mut self.eq);
        for b in &mut self.bands {
            band(w, b);
        }

        let c = &mut self.compressor;
        w.flag(&mut c.on);
        w.number(&mut c.threshold, -60.0, 0.0);
        w.number(&mut c.ratio, 1.5, 10.0);
        w.number(&mut c.knee, 0.0, 24.0);
        w.number(&mut c.attack, 0.1, 100.0);
        w.number(&mut c.release, 10.0, 1000.0);
        w.flag(&mut c.auto_release);
        w.number(&mut c.make_up, 0.0, 24.0);
        w.flag(&mut c.auto_make_up);
        w.number(&mut c.mix, 0.0, 1.0);
        w.flag(&mut c.rms);
        w.number(&mut c.side_cut, 20.0, 300.0);

        w.number(&mut self.air, 0.0, 1.0);
        w.number(&mut self.ceiling, -12.0, 0.0);
        w.number(&mut self.output, -24.0, 24.0);
    }

    pub fn words(&self) -> Words {
        let mut words = [0; WORDS];
        let mut s = *self;
        s.pass(&mut Out {
            words: &mut words,
            at: 0,
        });
        words
    }

    /// Whatever is in the words, these are settings it can work with.
    pub fn from_words(words: &Words) -> Settings {
        let mut s = Settings::default();
        s.pass(&mut In { words, at: 0 });
        s
    }

    /// The bands that are at work.
    pub fn equaliser(&self) -> Bands {
        if self.eq {
            self.bands
        } else {
            [Band::OFF; BANDS]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_come_out_as_they_went_in() {
        for profile in Profile::ALL {
            let s = profile.settings();
            assert_eq!(Settings::from_words(&s.words()), s, "{profile:?}");
        }
        let mut s = Settings::default();
        s.gate.ratio = None;
        s.bands[7] = Band {
            on: true,
            shape: Shape::Notch,
            hz: 7777.0,
            q: 11.0,
            db: -3.0,
        };
        s.output = -7.5;
        assert_eq!(Settings::from_words(&s.words()), s);
        // The last field has its place, with room behind it.
        assert!(s.words()[WORDS - 20..].iter().all(|w| *w == 0));
    }

    #[test]
    fn nonsense_becomes_settings_in_their_ranges() {
        let mut seed = 1u32;
        for round in 0..2000 {
            let words: Words = std::array::from_fn(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                match round % 4 {
                    0 => seed,
                    1 => f32::NAN.to_bits(),
                    2 => f32::INFINITY.to_bits() | (seed & 0x8000_0000),
                    _ => ((seed as f32 / u32::MAX as f32 - 0.5) * 1e4).to_bits(),
                }
            });
            let s = Settings::from_words(&words);
            // Read again it is the same: nothing was out of its range.
            assert_eq!(Settings::from_words(&s.words()), s);
        }
    }
}
