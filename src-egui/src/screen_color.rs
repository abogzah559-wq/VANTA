//! The colour filter over the whole screen (the capture panel's "Game
//! filters"), through Windows' Magnification API: one colour matrix that
//! DWM applies to everything it draws. It is Windows' own way of doing its
//! colour filters, so it costs the GPU nothing worth measuring.
//!
//! A game in exclusive full screen bypasses DWM, so the filter does not
//! reach it; borderless and windowed games (most today) get it.
//!
//! The Magnification API is used from one thread of its own, which also
//! clears the filter when the app ends.

use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};

type Matrix = [[f32; 5]; 5];

/// The filter thread's inbox, and the last matrix sent there.
struct Link {
    tx: Sender<Option<Matrix>>,
    sent: Option<Option<Matrix>>,
}

static LINK: OnceLock<Mutex<Link>> = OnceLock::new();

/// Lays `matrix` over the screen, or takes the filter off (`None`).
/// Cheap enough to call every frame: only a change is passed on, and
/// nothing starts until a filter is first wanted.
pub fn apply(matrix: Option<Matrix>) {
    if matrix.is_none() && LINK.get().is_none() {
        return;
    }
    let link = LINK.get_or_init(|| {
        Mutex::new(Link {
            tx: start(),
            sent: None,
        })
    });
    let mut link = link.lock().unwrap_or_else(|e| e.into_inner());
    if link.sent != Some(matrix) {
        link.sent = Some(matrix);
        let _ = link.tx.send(matrix);
    }
}

fn start() -> Sender<Option<Matrix>> {
    let (tx, rx) = mpsc::channel::<Option<Matrix>>();
    let _ = std::thread::Builder::new()
        .name("screen-color".into())
        .spawn(move || {
            let mut current: Option<Matrix> = None;
            let mut ready = false;
            while let Ok(mut next) = rx.recv() {
                // Only the newest of a quick run of changes (a slider drag).
                while let Ok(n) = rx.try_recv() {
                    next = n;
                }
                if next == current {
                    continue;
                }
                if !ready {
                    ready = sys::init();
                    if !ready {
                        continue;
                    }
                }
                if sys::set(next.as_ref()) {
                    current = next;
                }
            }
            if ready {
                sys::set(None);
                sys::uninit();
            }
        });
    tx
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod sys {
    use super::Matrix;
    use windows::Win32::UI::Magnification::{
        MagInitialize, MagSetFullscreenColorEffect, MagUninitialize, MAGCOLOREFFECT,
    };

    const IDENTITY: Matrix = [
        [1.0, 0.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 0.0, 1.0],
    ];

    pub fn init() -> bool {
        // SAFETY: no arguments.
        unsafe { MagInitialize().as_bool() }
    }

    pub fn uninit() {
        // SAFETY: paired with a successful `init` on this thread.
        unsafe {
            let _ = MagUninitialize();
        }
    }

    pub fn set(m: Option<&Matrix>) -> bool {
        let m = m.unwrap_or(&IDENTITY);
        let mut effect = MAGCOLOREFFECT::default();
        for (r, row) in m.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                effect.transform[r * 5 + c] = *v;
            }
        }
        // SAFETY: a filled struct of ours, read for the call only.
        unsafe { MagSetFullscreenColorEffect(&effect).as_bool() }
    }
}

#[cfg(not(windows))]
mod sys {
    use super::Matrix;
    pub fn init() -> bool {
        false
    }
    pub fn uninit() {}
    pub fn set(_: Option<&Matrix>) -> bool {
        false
    }
}
