//! Four made-up app icons the Apps page shows each look on: a browser, a
//! music player, a chat app and a game, as plain drawn symbols on coloured
//! tiles. They stand in for "any app": nobody's logo, and not the user's
//! own apps, so the page reads the same on every PC and in every picture
//! of it.

use image::RgbaImage;
use std::sync::OnceLock;

/// The pixels the samples are drawn at.
pub const SIDE: u32 = 96;

/// What each sample stands for, in the order they are shown.
pub const KINDS: [&str; 4] = ["browser", "music", "chat", "game"];

/// A tile with round corners in `colour`, and `symbol` on it.
fn tile(colour: &str, symbol: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 96"><rect x="4" y="4" width="88" height="88" rx="22" fill="{colour}"/>{symbol}</svg>"##
    )
}

fn sources() -> [String; 4] {
    [
        // A globe: the round world with its lines.
        tile(
            "#2F6BFF",
            r##"<g fill="none" stroke="#fff" stroke-width="5"><circle cx="48" cy="48" r="23"/><ellipse cx="48" cy="48" rx="10" ry="23"/><path d="M25 48h46"/></g>"##,
        ),
        // Two joined notes.
        tile(
            "#F0325A",
            r##"<g fill="#fff"><path d="M38 31l28-7v9l-28 7z"/><rect x="38" y="33" width="5" height="31"/><rect x="61" y="27" width="5" height="31"/><ellipse cx="34" cy="64" rx="9" ry="7"/><ellipse cx="57" cy="58" rx="9" ry="7"/></g>"##,
        ),
        // A speech bubble.
        tile(
            "#17964A",
            r##"<path fill="#fff" d="M30 27h36a9 9 0 0 1 9 9v19a9 9 0 0 1-9 9H51L38 75V64h-8a9 9 0 0 1-9-9V36a9 9 0 0 1 9-9z"/>"##,
        ),
        // A game controller: its cross and two buttons.
        tile(
            "#E2600F",
            r##"<rect x="18" y="32" width="60" height="33" rx="16.5" fill="#fff"/><g stroke="#E2600F" stroke-width="5" stroke-linecap="round"><path d="M35 41v15M27.500 48.500h15"/></g><circle cx="58" cy="54" r="4" fill="#E2600F"/><circle cx="67" cy="44" r="4" fill="#E2600F"/>"##,
        ),
    ]
}

/// The four samples, drawn once.
pub fn all() -> &'static [RgbaImage; 4] {
    static DRAWN: OnceLock<[RgbaImage; 4]> = OnceLock::new();
    DRAWN.get_or_init(|| {
        sources().map(|svg| {
            crate::glyph_icon::draw_svg(&svg, None, SIDE)
                .unwrap_or_else(|| RgbaImage::new(SIDE, SIDE))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icon_looks::{self, Look, Mode};

    fn rgb(p: &image::Rgba<u8>) -> [f32; 3] {
        [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]
    }

    #[test]
    fn every_sample_is_a_coloured_tile_with_a_white_symbol() {
        assert_eq!(all().len(), KINDS.len());
        for (kind, img) in KINDS.iter().zip(all()) {
            assert_eq!(img.dimensions(), (SIDE, SIDE), "{kind}");
            assert_eq!(img.get_pixel(1, 1)[3], 0, "{kind}: round corners");
            // The tile's colour at its rim, and a share of white on it.
            let rim = *img.get_pixel(8, SIDE / 2);
            assert_eq!(rim[3], 255, "{kind}");
            let colour = icon_looks::main_colour(img).expect("a colour");
            assert!(
                rim.0[..3]
                    .iter()
                    .zip(colour)
                    .all(|(a, b)| a.abs_diff(b) <= 6),
                "{kind}: {rim:?} against {colour:?}"
            );
            let white = img
                .pixels()
                .filter(|p| p[3] == 255 && p[0] > 240 && p[1] > 240 && p[2] > 240)
                .count();
            let share = white as f32 / (SIDE * SIDE) as f32;
            assert!((0.06..0.45).contains(&share), "{kind}: {share} white");
        }
    }

    #[test]
    fn the_samples_differ_from_one_another() {
        let s = all();
        for i in 0..s.len() {
            for j in i + 1..s.len() {
                assert_ne!(s[i], s[j]);
                let (a, b) = (
                    icon_looks::main_colour(&s[i]).unwrap(),
                    icon_looks::main_colour(&s[j]).unwrap(),
                );
                let far: u32 = a.iter().zip(b).map(|(x, y)| u32::from(x.abs_diff(y))).sum();
                assert!(far > 120, "{} and {} look alike", KINDS[i], KINDS[j]);
            }
        }
    }

    /// Each look shows on the samples as it will on real apps: the symbol
    /// readable on its tile, in every look.
    #[test]
    fn every_look_reads_on_every_sample() {
        for (kind, img) in KINDS.iter().zip(all()) {
            for mode in Mode::ALL {
                for hue in [0.0, 0.33, 0.58, 0.8] {
                    let look = Look {
                        mode,
                        hue,
                        strength: 0.8,
                    };
                    let out = icon_looks::restyle(img, &look);
                    let tile = rgb(out.get_pixel(8, SIDE / 2));
                    let best = out
                        .pixels()
                        .filter(|p| p[3] == 255)
                        .map(|p| icon_looks::contrast(rgb(p), tile))
                        .fold(1.0f32, f32::max);
                    assert!(
                        best >= icon_looks::MIN_CONTRAST - 0.05,
                        "{kind} in {look:?}: {best}"
                    );
                }
            }
        }
    }
}
