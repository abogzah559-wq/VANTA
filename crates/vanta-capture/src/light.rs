//! The arithmetic of light (`05` C2): what the numbers of an HDR screen's
//! pictures mean, how they are written in an HDR video, and how they are
//! brought down to an ordinary one. The graphics card does the work (see
//! `win/shade.rs`); the constants it uses come from here, and its tests hold
//! it to these functions.

/// The brightest the PQ curve can say, nits.
pub const PQ_MOST: f64 = 10_000.0;

/// What 1.0 is in the pictures of an HDR screen, nits.
pub const UNIT: f64 = 80.0;

/// White of ordinary pictures shown among HDR ones where no screen says
/// (ITU-R BT.2408).
pub const WHITE: f64 = 203.0;

const M1: f64 = 2610.0 / 16384.0;
const M2: f64 = 2523.0 / 4096.0 * 128.0;
const C1: f64 = 3424.0 / 4096.0;
const C2: f64 = 2413.0 / 4096.0 * 32.0;
const C3: f64 = 2392.0 / 4096.0 * 32.0;

/// Light as the PQ curve writes it (SMPTE ST 2084), 0 to 1.
pub fn pq(nits: f64) -> f64 {
    let y = (nits / PQ_MOST).clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2)
}

/// The light of what the PQ curve wrote, nits.
pub fn nits(pq: f64) -> f64 {
    let e = pq.clamp(0.0, 1.0).powf(1.0 / M2);
    ((e - C1).max(0.0) / (C2 - C3 * e)).powf(1.0 / M1) * PQ_MOST
}

/// Light as ordinary pictures write it (sRGB), 0 to 1.
pub fn srgb(light: f64) -> f64 {
    let c = light.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// The light of what an ordinary picture wrote.
pub fn from_srgb(code: f64) -> f64 {
    if code <= 0.040_45 {
        code / 12.92
    } else {
        ((code + 0.055) / 1.055).powf(2.4)
    }
}

pub type Matrix = [[f64; 3]; 3];

/// Red, green, blue and white, as CIE x and y.
pub type Primaries = [(f64, f64); 4];

const D65: (f64, f64) = (0.3127, 0.3290);
/// Of ordinary pictures.
pub const BT709: Primaries = [(0.640, 0.330), (0.300, 0.600), (0.150, 0.060), D65];
/// Of HDR videos.
pub const BT2020: Primaries = [(0.708, 0.292), (0.170, 0.797), (0.131, 0.046), D65];

pub fn turn(m: &Matrix, c: [f64; 3]) -> [f64; 3] {
    m.map(|r| r[0] * c[0] + r[1] * c[1] + r[2] * c[2])
}

fn times(a: &Matrix, b: &Matrix) -> Matrix {
    let mut out = [[0.0; 3]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    out
}

fn inverse(m: &Matrix) -> Matrix {
    let minor = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let whole: f64 = (0..3).map(|c| m[0][c] * minor(0, c)).sum();
    let mut out = [[0.0; 3]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = minor(c, r) / whole;
        }
    }
    out
}

/// From a picture's own colours to CIE XYZ.
fn to_xyz(p: &Primaries) -> Matrix {
    let xyz = |(x, y): (f64, f64)| [x / y, 1.0, (1.0 - x - y) / y];
    let [r, g, b, w] = p.map(xyz);
    let columns = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    // How much of each makes white.
    let share = turn(&inverse(&columns), w);
    columns.map(|row| [row[0] * share[0], row[1] * share[1], row[2] * share[2]])
}

/// From one set of primaries to another with the same white.
pub fn between(from: &Primaries, to: &Primaries) -> Matrix {
    times(&inverse(&to_xyz(to)), &to_xyz(from))
}

/// How what is brighter than ordinary white is brought under it: the curve
/// of ITU-R BT.2390. Up to its knee light stays as it is; above it, it is
/// pressed together, so that the brightest the screen shows becomes white
/// and nothing is cut off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Roll {
    /// The brightest there is, as PQ.
    pub peak: f64,
    /// Where it begins, and where the brightest ends up, as shares of it.
    pub knee: f64,
    pub top: f64,
}

impl Roll {
    pub fn new(peak: f64, white: f64) -> Self {
        let peak = pq(peak.max(white));
        let top = pq(white) / peak;
        Self {
            peak,
            knee: 1.5 * top - 0.5,
            top,
        }
    }

    /// Light, nits, before and after.
    pub fn apply(&self, light: f64) -> f64 {
        let e = (pq(light) / self.peak).min(1.0);
        if e <= self.knee {
            return light;
        }
        let t = (e - self.knee) / (1.0 - self.knee);
        let (t2, t3) = (t * t, t * t * t);
        let e = (2.0 * t3 - 3.0 * t2 + 1.0) * self.knee
            + (t3 - 2.0 * t2 + t) * (1.0 - self.knee)
            + (3.0 * t2 - 2.0 * t3) * self.top;
        nits(e * self.peak)
    }
}

/// The screen what is captured comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    /// What 1.0 is in its pictures, nits.
    pub unit: f64,
    /// White of the ordinary windows on it, nits.
    pub white: f64,
    /// The brightest it shows, nits.
    pub peak: f64,
}

impl Light {
    /// An ordinary screen's.
    pub const PLAIN: Self = Self {
        unit: WHITE,
        white: WHITE,
        peak: WHITE,
    };

    /// An HDR screen's, from what Windows says of it. What cannot be true
    /// is taken for the usual.
    pub fn hdr(white: f64, peak: f64) -> Self {
        let sane = |v: f64, usual: f64| {
            if (80.0..=PQ_MOST).contains(&v) {
                v
            } else {
                usual
            }
        };
        let white = sane(white, WHITE);
        Self {
            unit: UNIT,
            white,
            peak: sane(peak, 1000.0).max(white),
        }
    }

    /// A pixel of the screen (linear, BT.709, 1.0 is `unit`) as an ordinary
    /// picture has it.
    pub fn plain(&self, pixel: [f64; 3]) -> [f64; 3] {
        let wide = between(&BT709, &BT2020);
        let c = turn(&wide, pixel.map(|v| v * self.unit)).map(|v| v.max(0.0));
        let most = c[0].max(c[1]).max(c[2]);
        let kept = if most > 0.0 {
            Roll::new(self.peak, self.white).apply(most) / most
        } else {
            1.0
        };
        turn(&between(&BT2020, &BT709), c.map(|v| v * kept)).map(|v| srgb(v / self.white))
    }

    /// The same pixel as an HDR video has it, before its luma is taken out.
    pub fn deep(&self, pixel: [f64; 3]) -> [f64; 3] {
        turn(&between(&BT709, &BT2020), pixel.map(|v| v * self.unit)).map(pq)
    }
}

/// A pixel's luma and chroma in an HDR video, as ten bit numbers.
pub fn luma_chroma(c: [f64; 3]) -> [f64; 3] {
    let y = 0.2627 * c[0] + 0.6780 * c[1] + 0.0593 * c[2];
    [
        64.0 + 876.0 * y,
        512.0 + 896.0 * (c[2] - y) / 1.8814,
        512.0 + 896.0 * (c[0] - y) / 1.4746,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn near(a: f64, b: f64, by: f64) -> bool {
        (a - b).abs() <= by
    }

    #[test]
    fn the_curve_is_the_standards() {
        // Values of ITU-R BT.2408 and ST 2084: 100 nits is at 51 %, 203 at
        // 58 %, 1,000 at 75 %, 10,000 at the top.
        for (light, code) in [
            (100.0, 0.508),
            (203.0, 0.581),
            (1000.0, 0.752),
            (10_000.0, 1.0),
        ] {
            assert!(near(pq(light), code, 0.0006), "{light}: {}", pq(light));
        }
        assert!(pq(0.0) < 1e-6);
    }

    #[test]
    fn the_colours_are_the_standards() {
        // ITU-R BT.2087: from BT.709 to BT.2020.
        let known = [
            [0.6274, 0.3293, 0.0433],
            [0.0691, 0.9195, 0.0114],
            [0.0164, 0.0880, 0.8956],
        ];
        for (row, right) in between(&BT709, &BT2020).iter().zip(known) {
            for (v, k) in row.iter().zip(right) {
                assert!(near(*v, k, 0.0002), "{v} {k}");
            }
        }
        // White is white in both.
        for v in turn(&between(&BT709, &BT2020), [1.0; 3]) {
            assert!(near(v, 1.0, 1e-9));
        }
    }

    #[test]
    fn black_and_white_are_where_a_player_looks_for_them() {
        assert_eq!(luma_chroma([0.0; 3]).map(f64::round), [64.0, 512.0, 512.0]);
        assert_eq!(luma_chroma([1.0; 3]).map(f64::round), [940.0, 512.0, 512.0]);
        // The most of a colour is the end of the scale.
        assert!(near(luma_chroma([0.0, 0.0, 1.0])[1], 960.0, 0.1));
        assert!(near(luma_chroma([1.0, 0.0, 0.0])[2], 960.0, 0.1));
    }

    #[test]
    fn an_ordinary_screen_is_left_as_it_is() {
        let white = 1.0;
        for code in [0.0, 0.1, 0.5, 0.9, 1.0] {
            let light = from_srgb(code) * white;
            for v in Light::PLAIN.plain([light, light * 0.5, light * 0.1]) {
                assert!(v.is_finite());
            }
            assert!(near(Light::PLAIN.plain([light; 3])[1], code, 1e-6));
        }
    }

    #[test]
    fn what_windows_says_wrongly_is_not_believed() {
        assert_eq!(Light::hdr(0.0, 0.0).white, WHITE);
        assert_eq!(Light::hdr(0.0, 0.0).peak, 1000.0);
        assert_eq!(Light::hdr(f64::NAN, f64::INFINITY), Light::hdr(0.0, 0.0));
        // A screen no brighter than its white.
        assert_eq!(Light::hdr(400.0, 270.0).peak, 400.0);
    }

    proptest! {
        #[test]
        fn light_comes_back(light in 0.0..10_000.0f64) {
            prop_assert!(near(nits(pq(light)), light, light * 1e-6 + 1e-6));
            let code = light / 10_000.0;
            prop_assert!(near(from_srgb(srgb(code)), code, 1e-6));
        }

        /// Dark and middling light stays, brighter light stays brighter,
        /// and the brightest is white.
        #[test]
        fn highlights_are_pressed_and_not_cut(
            white in 80.0..480.0f64,
            more in 0.0..2000.0f64,
            a in 0.0..1.0f64,
            b in 0.0..1.0f64,
        ) {
            let peak = white + more;
            let roll = Roll::new(peak, white);
            prop_assert!(near(roll.apply(peak), white, white * 0.001));
            let (a, b) = (a.min(b) * peak, a.max(b) * peak);
            prop_assert!(roll.apply(a) <= roll.apply(b) + 1e-6);
            prop_assert!(roll.apply(b) <= b + 1e-6, "never brighter than it was");
            let still = nits(roll.knee.max(0.0) * roll.peak);
            prop_assert!(near(roll.apply(still * 0.99), still * 0.99, 1e-6));
        }
    }
}
