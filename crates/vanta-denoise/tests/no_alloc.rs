//! The light engine works on the audio engine's own thread (`06` M2): it
//! takes no memory there and gives none back, not even with the first sound
//! a thread brings. And nothing a microphone gives makes it panic: that
//! would end Windows' audio engine.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use vanta_audio::aside::HOP;
use vanta_audio::keeper::Made;
use vanta_audio::settings::Engine;
use vanta_audio::testing::hiss;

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

#[test]
fn the_light_engine_takes_no_memory_and_never_fails() {
    // The counting works: this is seen.
    assert!(taken(|| drop(std::hint::black_box(vec![1u8; 100]))) >= 2);

    let Some(Made::Here(mut light)) = vanta_denoise::make(Engine::Light) else {
        panic!("it works where the sound comes");
    };
    let hiss = hiss(3, 200 * HOP, -20.0);
    // Each hop on a thread that never saw it, then all kinds on one.
    for hop in hiss.as_chunks::<HOP>().0.iter().take(5) {
        let light = &mut light;
        std::thread::scope(|s| {
            s.spawn(move || {
                let taken = taken(|| {
                    light.hop(hop, &mut [0.0; HOP]);
                });
                assert_eq!(taken, 0);
            });
        });
    }
    let odd = [
        0.0,
        1e-40,
        -1.0,
        8.0,
        1e9,
        f32::MAX,
        -f32::MAX,
        f32::INFINITY,
        f32::NAN,
    ];
    for (n, hop) in hiss.as_chunks::<HOP>().0.iter().enumerate() {
        let mut hop = *hop;
        match n % 4 {
            0 => hop.fill(odd[n / 4 % odd.len()]),
            1 => hop[n % HOP] = odd[n / 4 % odd.len()],
            2 => hop.iter_mut().step_by(48).for_each(|s| *s = 1.0),
            _ => {}
        }
        let taken = taken(|| {
            light.hop(&hop, &mut [0.0; HOP]);
        });
        assert_eq!(taken, 0, "hop {n}");
    }
}
