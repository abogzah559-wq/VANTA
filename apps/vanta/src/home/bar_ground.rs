//! What a bar that lets it through stands on (`None`, `Clear`, `Liquid`): the
//! wallpaper along its edge of the screen, for its text and icons to take
//! the mode that reads there. Read off the UI thread, once a wallpaper.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use vanta_core::bar_look::{Back, BarLook, Glass, Rgb};

use crate::lock_ext::LockSafe;

/// The wallpaper, when it was written, and whether its top was read.
type Of = (PathBuf, SystemTime, bool);

/// The last one read, and its colour there (none while it is read, or when
/// it does not read).
static READ: Mutex<Option<(Of, Option<Rgb>)>> = Mutex::new(None);

/// A colour of the tests' in place of the wallpaper's.
static FAKE: Mutex<Option<Rgb>> = Mutex::new(None);

/// The wallpaper is `colour` from now on (tests); none: Windows' own.
pub fn use_fake(colour: Option<Rgb>) {
    *FAKE.lock_safe() = colour;
}

/// How much of a picture's height the bar's edge is.
const EDGE: f32 = 0.06;

/// The wallpaper's colour under a bar with `look`, once it is known: none
/// for a look that lays the bar on something of its own.
pub fn under(look: &BarLook) -> Option<Rgb> {
    if !shows_it(look) {
        return None;
    }
    let fake = *FAKE.lock_safe();
    if fake.is_some() {
        return fake;
    }
    READ.lock_safe().as_ref().and_then(|(_, colour)| *colour)
}

fn shows_it(look: &BarLook) -> bool {
    matches!(
        look.back,
        Back::None | Back::Glass(Glass::Clear | Glass::Liquid)
    )
}

/// Reads the wallpaper along the bar's edge (`top`, or the bottom) when a
/// bar with `look` shows it and it is not the one read last; `read` is
/// called on another thread once it is.
pub fn follow(look: &BarLook, top: bool, read: impl FnOnce() + Send + 'static) {
    if !shows_it(look) || FAKE.lock_safe().is_some() {
        return;
    }
    let Some((file, written)) = crate::accent::background_stamp() else {
        return;
    };
    let now = (file, written, top);
    {
        let mut last = READ.lock_safe();
        if last.as_ref().is_some_and(|(of, _)| *of == now) {
            return;
        }
        *last = Some((now.clone(), None));
    }
    let reads = std::thread::Builder::new()
        .name("bar-ground".into())
        .spawn(move || {
            let picture = std::fs::read(&now.0)
                .ok()
                .and_then(|bytes| image::load_from_memory(&bytes).ok());
            let colour = picture.map(|p| along(&p.thumbnail(64, 64).to_rgb8(), top));
            let mut last = READ.lock_safe();
            match (last.as_mut(), colour) {
                (Some((of, known)), Some(_)) if *of == now => *known = colour,
                // It did not read (Windows may still write it): again when
                // Windows next says something changed.
                (Some((of, _)), None) if *of == now => *last = None,
                _ => {}
            }
            drop(last);
            if colour.is_some() {
                read();
            }
        });
    if let Err(e) = reads {
        crate::log::error("bar", &e);
        READ.lock_safe().take();
    }
}

/// The mean colour of `picture` along its top or its bottom.
fn along(picture: &image::RgbImage, top: bool) -> Rgb {
    let (w, h) = picture.dimensions();
    let deep = ((h as f32 * EDGE).ceil() as u32).clamp(1, h.max(1));
    let from = if top { 0 } else { h.saturating_sub(deep) };
    let mut sum = [0u64; 3];
    for y in from..(from + deep).min(h) {
        for x in 0..w {
            for (s, c) in sum.iter_mut().zip(picture.get_pixel(x, y).0) {
                *s += u64::from(c);
            }
        }
    }
    let count = u64::from(w * deep).max(1);
    sum.map(|s| (s / count).min(255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_s_own_edge_of_the_wallpaper_is_what_counts() {
        // A bright sky over dark ground.
        let picture = image::RgbImage::from_fn(64, 36, |_, y| {
            image::Rgb(if y < 18 {
                [240, 244, 250]
            } else {
                [20, 24, 20]
            })
        });
        assert_eq!(along(&picture, true), [240, 244, 250]);
        assert_eq!(along(&picture, false), [20, 24, 20]);
        let one = image::RgbImage::from_pixel(1, 1, image::Rgb([9, 8, 7]));
        assert_eq!(along(&one, false), [9, 8, 7]);
    }

    #[test]
    fn only_a_bar_that_lets_it_through_asks_for_the_wallpaper() {
        let look = |back| BarLook {
            back,
            ..BarLook::default()
        };
        assert!(shows_it(&look(Back::None)));
        assert!(shows_it(&look(Back::Glass(Glass::Clear))));
        for back in [Back::Colour, Back::Gradient, Back::Glass(Glass::Frosted)] {
            assert!(!shows_it(&look(back)));
        }
    }
}
