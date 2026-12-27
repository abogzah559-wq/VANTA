//! The colour of the desktop's background, for an accent taken from it
//! (Aesthetics → Colours) and taken again when the background changes.

fn to_hsl([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    (h, s.min(1.0), l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h.rem_euclid(360.0) / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let u = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [u(r), u(g), u(b)]
}

/// The colour a picture is mostly made of, as an accent: the hue most of
/// its coloured part has, at a strength and lightness that read well on
/// both dark and light surfaces. A picture with no colour to speak of
/// gives a quiet grey.
pub fn dominant(pixels: impl Iterator<Item = [u8; 3]>) -> [u8; 3] {
    const BUCKETS: usize = 36;
    // Per hue bucket: weight, and the weighted sums of the hue (as a
    // direction), the saturation and the lightness.
    let mut b = [(0f32, 0f32, 0f32, 0f32, 0f32); BUCKETS];
    for px in pixels {
        let (h, s, l) = to_hsl(px);
        if s < 0.2 || !(0.12..=0.9).contains(&l) {
            continue;
        }
        // Vivid, mid-light pixels say the most about a picture's colour.
        let w = s * (1.0 - (l - 0.5).abs());
        let slot = &mut b[((h / 360.0 * BUCKETS as f32) as usize).min(BUCKETS - 1)];
        let rad = h.to_radians();
        slot.0 += w;
        slot.1 += w * rad.cos();
        slot.2 += w * rad.sin();
        slot.3 += w * s;
        slot.4 += w * l;
    }
    // A bucket with its two neighbours: a hue spread over a border between
    // buckets is not lost to a narrower one.
    let joined = |i: usize| {
        let (p, n) = (b[(i + BUCKETS - 1) % BUCKETS], b[(i + 1) % BUCKETS]);
        let c = b[i];
        (
            c.0 + p.0 + n.0,
            c.1 + p.1 + n.1,
            c.2 + p.2 + n.2,
            c.3 + p.3 + n.3,
            c.4 + p.4 + n.4,
        )
    };
    let best = (0..BUCKETS)
        .map(joined)
        .max_by(|x, y| x.0.total_cmp(&y.0))
        .unwrap_or_default();
    if best.0 < 1e-3 {
        return [0x7A, 0x75, 0x74];
    }
    let hue = best.2.atan2(best.1).to_degrees().rem_euclid(360.0);
    let s = (best.3 / best.0).clamp(0.45, 0.8);
    let l = (best.4 / best.0).clamp(0.45, 0.58);
    from_hsl(hue, s, l)
}

/// The desktop background's file, as Windows names it; that and when it
/// was written, which tell one background from the next; its colour.
#[cfg(windows)]
pub use win::{background_file, background_stamp, from_background};

#[cfg(windows)]
mod win {

    /// The desktop background's file, as Windows names it.
    #[allow(unsafe_code)]
    pub fn background_file() -> Option<std::path::PathBuf> {
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let mut buf = [0u16; 520];
        // SAFETY: the buffer and its length in characters.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETDESKWALLPAPER,
                buf.len() as u32,
                Some(buf.as_mut_ptr().cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_ok();
        let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
        let named = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..end]));
        if ok && end > 0 && named.is_file() {
            return Some(named);
        }
        // The copy Windows keeps of the picture it shows.
        let copy = std::path::PathBuf::from(std::env::var_os("APPDATA")?)
            .join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
        copy.is_file().then_some(copy)
    }

    /// The background's file and when it was last written: a change of
    /// either is a new background.
    pub fn background_stamp() -> Option<(std::path::PathBuf, std::time::SystemTime)> {
        let file = background_file()?;
        let at = std::fs::metadata(&file).ok()?.modified().ok()?;
        Some((file, at))
    }

    pub fn from_background() -> Option<[u8; 3]> {
        let file = background_file()?;
        let bytes = std::fs::read(file).ok()?;
        let small = image::load_from_memory(&bytes)
            .ok()?
            .thumbnail(96, 96)
            .to_rgb8();
        Some(super::dominant(small.pixels().map(|p| p.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_one_colour_gives_that_hue() {
        let blue = dominant(std::iter::repeat_n([20, 60, 200], 500));
        let (h, _, _) = to_hsl(blue);
        assert!((215.0..235.0).contains(&h), "{h}");
    }

    #[test]
    fn the_coloured_part_wins_over_grey_black_and_white() {
        let pixels = std::iter::repeat_n([128, 128, 128], 600)
            .chain(std::iter::repeat_n([5, 5, 5], 600))
            .chain(std::iter::repeat_n([250, 250, 250], 600))
            .chain(std::iter::repeat_n([200, 40, 40], 80));
        let (h, s, _) = to_hsl(dominant(pixels));
        assert!(!(15.0..=345.0).contains(&h), "{h}");
        assert!(s >= 0.44, "{s}");
    }

    #[test]
    fn a_picture_with_no_colour_gives_grey() {
        let c = dominant(std::iter::repeat_n([90, 90, 90], 300));
        let (_, s, _) = to_hsl(c);
        assert!(s < 0.1);
        assert_eq!(dominant(std::iter::empty()), c);
    }

    #[test]
    fn the_accent_is_never_too_dark_or_too_pale() {
        for px in [[10, 10, 60], [230, 230, 255], [60, 5, 5]] {
            let (_, s, l) = to_hsl(dominant(std::iter::repeat_n(px, 100)));
            // A nearly black or nearly white picture has no colour to give.
            if s > 0.1 {
                assert!((0.44..=0.59).contains(&l), "{px:?}: {l}");
            }
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        /// Whatever a picture is made of, the accent taken from it reads on
        /// dark and on light: never nearly black, never nearly white.
        #[test]
        fn any_picture_gives_an_accent_that_reads(
            pixels in proptest::collection::vec(proptest::array::uniform3(0u8..=255), 0..200),
        ) {
            let (_, _, l) = to_hsl(dominant(pixels.into_iter()));
            proptest::prop_assert!((0.43..=0.60).contains(&l), "{l}");
        }

        /// A colour goes to hue, strength and lightness and comes back.
        #[test]
        fn a_colour_survives_the_way_there_and_back(c in proptest::array::uniform3(0u8..=255)) {
            let (h, s, l) = to_hsl(c);
            let back = from_hsl(h, s, l);
            for i in 0..3 {
                proptest::prop_assert!((i32::from(back[i]) - i32::from(c[i])).abs() <= 2, "{c:?} {back:?}");
            }
        }

    }
}
