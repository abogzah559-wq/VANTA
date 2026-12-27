//! How a picture is made smaller or larger (`05` C2): what each new pixel
//! takes from the old ones, with the Lanczos window of three lobes. The
//! graphics card does the adding up; here are the numbers it uses.

/// Lobes either side.
const LOBES: f64 = 3.0;

/// What each new pixel of a line takes from the old line.
#[derive(Debug, Clone, PartialEq)]
pub struct Taps {
    /// Old pixels for each new one.
    pub each: usize,
    /// For each new pixel: the first old one (it may lie before the line's
    /// beginning, where its first pixel is meant), then the shares, which
    /// add up to one.
    pub rows: Vec<f32>,
}

fn window(x: f64) -> f64 {
    let x = x.abs();
    if x < 1e-9 {
        return 1.0;
    }
    if x >= LOBES {
        return 0.0;
    }
    let p = std::f64::consts::PI * x;
    LOBES * p.sin() * (p / LOBES).sin() / (p * p)
}

impl Taps {
    /// For a line of `from` pixels made `to` long.
    pub fn new(from: u32, to: u32) -> Self {
        let step = f64::from(from.max(1)) / f64::from(to.max(1));
        // Made smaller, the window covers all of what becomes one pixel.
        let stretch = step.max(1.0);
        let reach = LOBES * stretch;
        let each = (2.0 * reach).ceil() as usize;
        let mut rows = Vec::with_capacity((each + 1) * to as usize);
        for n in 0..to {
            // The new pixel's middle, in old pixels counted from the middle
            // of the first.
            let middle = (f64::from(n) + 0.5) * step - 0.5;
            let first = (middle - reach).ceil();
            let shares: Vec<f64> = (0..each)
                .map(|i| window((first + i as f64 - middle) / stretch))
                .collect();
            let all: f64 = shares.iter().sum();
            rows.push(first as f32);
            rows.extend(shares.iter().map(|s| (s / all) as f32));
        }
        Self { each, rows }
    }

    /// One line, by the processor.
    pub fn apply(&self, line: &[f32]) -> Vec<f32> {
        let last = line.len() as i64 - 1;
        self.rows
            .chunks(self.each + 1)
            .map(|row| {
                let first = row[0] as i64;
                row[1..]
                    .iter()
                    .enumerate()
                    .map(|(i, share)| line[(first + i as i64).clamp(0, last) as usize] * share)
                    .sum()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn the_same_length_is_the_same_line() {
        let line = [0.1, 0.9, 0.3, 0.0, 1.0];
        for (a, b) in Taps::new(5, 5).apply(&line).iter().zip(line) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn detail_too_fine_for_the_new_size_is_evened_out_not_picked_from() {
        // Lines one pixel wide, made a third shorter: a picker of single
        // pixels gives stripes that were never there.
        let line: Vec<f32> = (0..300).map(|i| (i % 2) as f32).collect();
        let small = Taps::new(300, 100).apply(&line);
        for v in &small[5..95] {
            assert!((v - 0.5).abs() < 0.02, "{v}");
        }
        // An edge stays an edge: within two new pixels.
        let line: Vec<f32> = (0..300).map(|i| f32::from(u8::from(i >= 150))).collect();
        let small = Taps::new(300, 100).apply(&line);
        assert!(small[47].abs() < 0.03 && (small[52] - 1.0).abs() < 0.03);
    }

    proptest! {
        #[test]
        fn an_even_colour_stays_and_nothing_is_missed(from in 1u32..4000, to in 1u32..4000) {
            let taps = Taps::new(from, to);
            prop_assert_eq!(taps.rows.len(), (taps.each + 1) * to as usize);
            for v in taps.apply(&vec![0.6; from as usize]) {
                prop_assert!((v - 0.6).abs() < 1e-4, "{}", v);
            }
            // The same from the other end: no shift to a side.
            let first = &taps.rows[1..=taps.each];
            let last = &taps.rows[taps.rows.len() - taps.each..];
            let (a, b) = (
                f64::from(taps.rows[0]) - 0.0,
                f64::from(from) - 1.0 - f64::from(taps.rows[taps.rows.len() - taps.each - 1]),
            );
            // The middle of the first pixel's shares, and of the last's
            // counted backwards.
            let centre = |start: f64, shares: &[f32], sign: f64| -> f64 {
                shares.iter().enumerate().map(|(i, s)| (start + sign * i as f64) * f64::from(*s)).sum()
            };
            let (a, b) = (centre(a, first, 1.0), centre(b, last, -1.0));
            prop_assert!((a - b).abs() < 0.01 * f64::from(from.max(to)) / f64::from(to) + 0.01, "{} {}", a, b);
        }
    }
}
