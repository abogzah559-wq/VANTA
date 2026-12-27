//! Colour measures for icons: Oklab, luminance and contrast as WCAG
//! measures them, and an icon's main colour.
//!
//! Colours here are linear-light RGB, 0–1, without alpha.

use super::canvas::{straight, Canvas};

/// Relative luminance (WCAG) of a linear-light colour.
#[must_use]
pub fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The contrast ratio (WCAG) between two luminances, 1–21.
#[must_use]
pub fn contrast(a: f32, b: f32) -> f32 {
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// A linear-light colour in Oklab: lightness 0–1, then a and b.
#[must_use]
pub fn oklab(c: [f32; 3]) -> [f32; 3] {
    let l = 0.412_221_47 * c[0] + 0.536_332_55 * c[1] + 0.051_445_995 * c[2];
    let m = 0.211_903_5 * c[0] + 0.680_699_5 * c[1] + 0.107_396_96 * c[2];
    let s = 0.088_302_46 * c[0] + 0.281_718_85 * c[1] + 0.629_978_7 * c[2];
    let (l, m, s) = (l.max(0.0).cbrt(), m.max(0.0).cbrt(), s.max(0.0).cbrt());
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// An Oklab colour in linear light, each channel cut to 0–1.
#[must_use]
pub fn from_oklab(lab: [f32; 3]) -> [f32; 3] {
    let l = lab[0] + 0.396_337_78 * lab[1] + 0.215_803_76 * lab[2];
    let m = lab[0] - 0.105_561_346 * lab[1] - 0.063_854_17 * lab[2];
    let s = lab[0] - 0.089_484_18 * lab[1] - 1.291_485_5 * lab[2];
    let (l, m, s) = (l * l * l, m * m * m, s * s * s);
    [
        (4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s).clamp(0.0, 1.0),
        (-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s).clamp(0.0, 1.0),
        (-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s).clamp(0.0, 1.0),
    ]
}

/// `c` with its Oklab lightness moved by `dl`: towards white or black,
/// its hue kept and its colour fading as it nears either (so it stays a
/// colour the screen can show).
#[must_use]
pub fn lighter(c: [f32; 3], dl: f32) -> [f32; 3] {
    let lab = oklab(c);
    let l = (lab[0] + dl).clamp(0.0, 1.0);
    let k = if dl >= 0.0 {
        if lab[0] < 1.0 {
            (1.0 - l) / (1.0 - lab[0])
        } else {
            0.0
        }
    } else if lab[0] > 0.0 {
        l / lab[0]
    } else {
        0.0
    };
    from_oklab([l, lab[1] * k, lab[2] * k])
}

/// The mean colour of what a picture covers, each pixel counted by its
/// alpha; `None` when it covers nothing.
#[must_use]
pub fn mean(c: &Canvas) -> Option<[f32; 3]> {
    let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
    for p in &c.px {
        sum[0] += p[0];
        sum[1] += p[1];
        sum[2] += p[2];
        n += p[3];
    }
    (n > 1e-3).then(|| [sum[0] / n, sum[1] / n, sum[2] / n])
}

/// The colour a picture is mostly painted in: among its coloured pixels
/// the hue most of them share (each counted by alpha and chroma), the
/// mean colour of those; when hardly anything is coloured, its mean
/// colour. `None` when it covers nothing.
#[must_use]
pub fn dominant(c: &Canvas) -> Option<[f32; 3]> {
    const BINS: usize = 24;
    let mut weight = [0.0f32; BINS];
    let mut sum = [[0.0f32; 3]; BINS];
    let (mut coloured, mut covered) = (0.0f32, 0.0f32);
    for &p in &c.px {
        if p[3] < 0.5 {
            continue;
        }
        covered += p[3];
        let lab = oklab(straight(p));
        let chroma = lab[1].hypot(lab[2]);
        if chroma < 0.04 {
            continue;
        }
        let hue = lab[2].atan2(lab[1]).rem_euclid(std::f32::consts::TAU);
        let bin = ((hue / std::f32::consts::TAU * BINS as f32) as usize).min(BINS - 1);
        let w = p[3] * chroma;
        weight[bin] += w;
        for k in 0..3 {
            sum[bin][k] += lab[k] * w;
        }
        coloured += p[3];
    }
    if covered <= 0.0 {
        return mean(c);
    }
    if coloured < covered * 0.1 {
        return mean(c);
    }
    // The best hue with its two neighbours.
    let best = (0..BINS)
        .max_by(|&a, &b| {
            let around =
                |i: usize| weight[(i + BINS - 1) % BINS] + weight[i] + weight[(i + 1) % BINS];
            around(a).total_cmp(&around(b))
        })
        .unwrap_or(0);
    let (mut lab, mut w) = ([0.0f32; 3], 0.0f32);
    for i in [(best + BINS - 1) % BINS, best, (best + 1) % BINS] {
        w += weight[i];
        for k in 0..3 {
            lab[k] += sum[i][k];
        }
    }
    (w > 0.0).then(|| from_oklab([lab[0] / w, lab[1] / w, lab[2] / w]))
}
