//! While sound is handled no memory is taken or given back (`06` M2):
//! Windows' audio engine calls from a thread that may not wait, and taking
//! memory can.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use vanta_audio::aside::{self, HOP};
use vanta_audio::keeper::{Kind, Made};
use vanta_audio::link::{Learn, Page};
use vanta_audio::seated::Seated;
use vanta_audio::settings::{Engine, Profile, Settings};

thread_local! {
    static WATCHED: Cell<bool> = const { Cell::new(false) };
    static TAKEN: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

fn count() {
    if WATCHED.get() {
        TAKEN.set(TAKEN.get() + 1);
    }
}

// SAFETY: Windows' own allocator, counted.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller's promise, passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        count();
        // SAFETY: as above.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn taken(during: impl FnOnce()) -> usize {
    TAKEN.set(0);
    WATCHED.set(true);
    during();
    WATCHED.set(false);
    TAKEN.get()
}

/// A model that does nothing.
struct Same;

impl aside::Engine for Same {
    fn delay(&self) -> usize {
        0
    }
    fn hop(&mut self, sound: &[f32; HOP], clean: &mut [f32; HOP]) -> f32 {
        *clean = *sound;
        1.0
    }
}

#[test]
fn a_block_of_sound_takes_no_memory() {
    // The counting works: this is seen.
    assert!(taken(|| drop(std::hint::black_box(vec![1u8; 100]))) >= 2);

    let page = Page::default();
    page.begin();
    let mut sets: Vec<Settings> = Profile::ALL.iter().map(|p| p.settings()).collect();
    sets.push(Settings {
        engine: Engine::Classic,
        hum: true,
        clicks: 1.0,
        air: 1.0,
        ..Profile::Streaming.settings()
    });
    sets.push(Settings {
        engine: Engine::Light,
        ..Profile::Streaming.settings()
    });
    sets.push(Settings::RAW);
    for (rate, channels) in [(44_100, 1), (48_000, 2), (96_000, 2)] {
        let seat = page.sit(1, rate as u32, channels as u32).expect("a seat");
        let kind = Kind {
            rate,
            channels,
            block: rate / 100,
        };
        let mut seated = Seated::new(kind, Some(seat));
        let mut keeper = seated.keeper(|engine| {
            Some(match engine {
                Engine::Light => Made::Here(Box::new(Same)),
                _ => Made::Aside(Box::new(Same)),
            })
        })();
        let mut seed = 5u32;
        let mut sound = vec![0f32; rate / 100 * channels];
        for round in 0..2000 {
            for s in &mut sound {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                *s = (seed as f32 / u32::MAX as f32 - 0.5) * 0.3;
            }
            if round % 50 == 0 {
                page.send(&sets[round / 50 % sets.len()].words());
                seat.ask();
            }
            if round % 700 == 0 {
                seat.learn(Learn::Asked);
                seat.tell_anew();
            }
            let taken = taken(|| {
                seated.block(&page, seat, &mut sound);
            });
            assert_eq!(taken, 0, "{rate}, {channels} channels, block {round}");
            // The model's own thread, which may; it is late now and then.
            if round % 90 > 2 {
                keeper.turn();
            }
        }
        seat.leave();
    }
}
