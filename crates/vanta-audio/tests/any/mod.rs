//! Whatever comes (`06` M7): `data` decides what the microphone gives,
//! what the app sends and what lies on the page both share. A fault here
//! would end Windows' audio engine, and with it every program's sound. For
//! the test beside and for `cargo fuzz` (`crates/vanta-audio/fuzz`).
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicU32, Ordering};

use vanta_audio::aside::{self, HOP};
use vanta_audio::keeper::{Kind, Made};
use vanta_audio::link::{Learn, Page, Seat};
use vanta_audio::seated::Seated;
use vanta_audio::settings::{Engine, Profile, Settings, WORDS};

/// The most that is done with one `data`.
const MOST: usize = 200;

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    /// Zero once there are no more.
    fn byte(&mut self) -> u8 {
        let Some((first, rest)) = self.0.split_first() else {
            return 0;
        };
        self.0 = rest;
        *first
    }

    fn word(&mut self) -> u32 {
        u32::from_le_bytes(std::array::from_fn(|_| self.byte()))
    }
}

/// A model that answers with what it is given and now and then with
/// something that is no sound.
struct Odd(u32);

impl aside::Engine for Odd {
    fn delay(&self) -> usize {
        0
    }

    fn hop(&mut self, sound: &[f32; HOP], clean: &mut [f32; HOP]) -> f32 {
        *clean = *sound;
        self.0 = self.0.wrapping_add(1);
        if self.0.is_multiple_of(7) {
            clean[self.0 as usize % HOP] = f32::NAN;
            return f32::INFINITY;
        }
        1.0
    }
}

/// One number of the page, wherever it is.
fn number(page: &Page, at: u32) -> &AtomicU32 {
    let all = size_of::<Page>() / size_of::<AtomicU32>();
    // SAFETY: inside the page, which is made of atomics that any bits are
    // good for and that only this thread looks at.
    unsafe {
        &*(&raw const *page)
            .cast::<AtomicU32>()
            .add(at as usize % all)
    }
}

/// Handles blocks of a tone for `seconds`; the last tenth of a second.
fn tone(seated: &mut Seated, page: &Page, seat: &Seat, kind: Kind, seconds: usize) -> Vec<f32> {
    let block = kind.rate / 100;
    let mut last = Vec::new();
    for b in 0..seconds * 100 {
        let mut sound: Vec<f32> = (0..block * kind.channels)
            .map(|i| {
                let t = (b * block + i / kind.channels) as f32 / kind.rate as f32;
                0.1 * (t * 440.0 * std::f32::consts::TAU).sin()
            })
            .collect();
        seated.block(page, seat, &mut sound);
        if b + 10 >= seconds * 100 {
            last.extend(sound);
        }
    }
    last
}

pub fn run(data: &[u8]) {
    let mut d = Bytes(data);
    let page = Page::default();
    page.begin();
    let kind = Kind {
        rate: [44_100, 48_000, 96_000][d.byte() as usize % 3],
        channels: 1 + d.byte() as usize % 2,
        block: 1 + d.word() as usize % 2048,
    };
    let seat = page
        .sit(1, kind.rate as u32, kind.channels as u32)
        .expect("a seat");
    let mut seated = Seated::new(kind, Some(seat));
    let mut keeper = seated.keeper(|engine| match engine {
        Engine::Neural => Some(Made::Aside(Box::new(Odd(0)))),
        Engine::Light => Some(Made::Here(Box::new(Odd(3)))),
        _ => None,
    })();
    for _ in 0..MOST {
        if d.0.is_empty() {
            break;
        }
        match d.byte() % 8 {
            0 => page.send(&std::array::from_fn::<u32, WORDS, _>(|_| d.word())),
            1 => {
                let mut words = Profile::ALL[d.byte() as usize % 4].settings().words();
                words[d.byte() as usize % WORDS] = d.word();
                page.send(&words);
            }
            2 => {
                let (at, value) = (d.word(), d.word());
                number(&page, at).store(value, Ordering::Relaxed);
            }
            3 => {
                seat.ask();
                seat.tell_anew();
                seat.learn(Learn::Asked);
            }
            4 => {
                keeper.turn();
            }
            how => {
                // No more than agreed: the effect cuts what is longer.
                let frames = d.word() as usize % (kind.block + 1);
                let (seed, loud) = (d.word(), d.word());
                let mut n = seed | 1;
                let mut sound = vec![0f32; frames * kind.channels];
                for s in &mut sound {
                    n ^= n << 13;
                    n ^= n >> 17;
                    n ^= n << 5;
                    *s = match how {
                        5 => f32::from_bits(n),
                        6 => f32::from_bits(loud),
                        _ => (n as f32 / u32::MAX as f32 - 0.5) * 2.0,
                    };
                }
                seated.block(&page, seat, &mut sound);
            }
        }
    }

    // Whatever it was: a voice after it is heard again.
    page.stop(false);
    for settings in [
        Settings {
            on: true,
            trim: 6.0,
            ..Settings::RAW
        },
        Profile::Streaming.settings(),
    ] {
        page.send(&settings.words());
        seat.ask();
        let last = tone(&mut seated, &page, seat, kind, 1);
        assert!(last.iter().all(|s| s.is_finite() && s.abs() <= 1.001));
        let loud = last.iter().fold(0f32, |m, s| m.max(s.abs()));
        if settings.trim == 6.0 {
            assert!((loud - 0.1995).abs() < 0.01, "{loud}");
        } else {
            assert!(loud > 0.0);
        }
    }
}
