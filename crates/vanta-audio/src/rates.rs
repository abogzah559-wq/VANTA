//! Sound of one rate as sound of another, a hundredth of a second at a time
//! (what a model wants is 48 kHz): a windowed sinc cut into phases, linear
//! in phase.

/// The samples of the lower rate the filter spans.
const SPAN: usize = 48;
/// The window's shape: 70 dB down where nothing may pass.
const BETA: f64 = 6.8;
/// The filter's middle, in parts of the lower rate: it is down where the
/// lower rate's sound ends.
const EDGE: f64 = 0.455;

fn common(a: usize, b: usize) -> usize {
    if b == 0 {
        a
    } else {
        common(b, a % b)
    }
}

/// The modified Bessel function of the first kind, order 0.
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..40 {
        term *= (x / 2.0 / f64::from(k)).powi(2);
        sum += term;
    }
    sum
}

/// Which rate's samples the sound is late by a whole number of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whole {
    Old,
    New,
}

pub struct Rates {
    whole: Whole,
    /// The rates' ratio is `up / down`.
    up: usize,
    down: usize,
    taps: usize,
    /// Where the first sample of a hop is taken, in parts of `up`.
    first: usize,
    /// `taps` factors for each phase, the oldest sample's first.
    phases: Vec<f32>,
    /// The last `taps` samples before the hop, and the hop.
    line: Vec<f32>,
}

impl Rates {
    /// From one rate to another, `hop` samples at a time, which must be a
    /// whole number of samples of the other rate as well.
    pub fn new(from: usize, to: usize, hop: usize, whole: Whole) -> Rates {
        let c = common(from, to);
        let (up, down) = (to / c, from / c);
        assert!(hop.is_multiple_of(down), "{hop} samples of {from} Hz");
        let low = from.min(to);
        // Eight at a time.
        let taps = (SPAN * from / low).next_multiple_of(8);
        let middle = up * taps / 2;
        let cut = EDGE * low as f64 / (from * up) as f64;
        let sinc = |n: usize| {
            let x = n as f64 - middle as f64;
            let window = 1.0 - (x / middle as f64).powi(2);
            let y = std::f64::consts::TAU * cut * x;
            let sinc = if x == 0.0 { 1.0 } else { y.sin() / y };
            sinc * bessel(BETA * window.max(0.0).sqrt())
        };
        let mut phases = Vec::with_capacity(up * taps);
        for phase in 0..up {
            let row: Vec<f64> = (0..taps).rev().map(|t| sinc(phase + t * up)).collect();
            // Every phase lets a steady level through as it is.
            let sum: f64 = row.iter().sum();
            phases.extend(row.iter().map(|f| (f / sum) as f32));
        }
        Rates {
            whole,
            up,
            down,
            taps,
            first: match whole {
                Whole::Old => 0,
                Whole::New => up * taps / 2 % down,
            },
            phases,
            line: vec![0.0; taps + hop],
        }
    }

    /// The samples the sound is late by, of the rate asked for.
    pub fn delay(&self) -> usize {
        match self.whole {
            Whole::Old => self.taps / 2,
            Whole::New => self.up * self.taps / 2 / self.down,
        }
    }

    /// A hop: `sound` of the old rate, `out` of the new.
    pub fn hop(&mut self, sound: &[f32], out: &mut [f32]) {
        self.line[self.taps..].copy_from_slice(sound);
        for (j, o) in out.iter_mut().enumerate() {
            let at = j * self.down + self.first;
            let (i, phase) = (at / self.up, at % self.up);
            let factors = &self.phases[phase * self.taps..][..self.taps];
            let heard = &self.line[i + 1..][..self.taps];
            let mut sums = [0f32; 8];
            let (f, _) = factors.as_chunks::<8>();
            let (h, _) = heard.as_chunks::<8>();
            for (f, h) in f.iter().zip(h) {
                for (s, (f, h)) in sums.iter_mut().zip(f.iter().zip(h)) {
                    *s += f * h;
                }
            }
            *o = sums.iter().sum();
        }
        self.line.copy_within(sound.len().., 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{level, tone};

    fn run(from: usize, to: usize, sound: &[f32]) -> (Vec<f32>, usize) {
        let mut r = Rates::new(from, to, from / 100, Whole::New);
        let mut out = vec![0.0; sound.len() / (from / 100) * (to / 100)];
        let hops = sound.chunks_exact(from / 100);
        for (s, o) in hops.zip(out.chunks_mut(to / 100)) {
            r.hop(s, o);
        }
        (out, r.delay())
    }

    #[test]
    fn a_tone_is_the_same_tone_at_another_rate() {
        for (from, to) in [
            (44_100, 48_000),
            (48_000, 44_100),
            (96_000, 48_000),
            (48_000, 96_000),
        ] {
            for hz in [100.0, 1000.0, 7000.0, 16_000.0] {
                let heard = tone(from as f32, hz, 0.0, from);
                let (out, late) = run(from, to, &heard);
                assert!(late <= to / 1000, "{from} to {to}: {late}");
                let wanted = tone(to as f32, hz, 0.0, to);
                let (a, b) = (&out[late + 2000..], &wanted[2000..out.len() - late]);
                let apart: Vec<f32> = a.iter().zip(b).map(|(a, b)| a - b).collect();
                let far = level(&apart) - level(b);
                assert!(far < -57.0, "{from} to {to}, {hz} Hz: {far:.1} dB");
            }
        }
    }

    #[test]
    fn what_the_lower_rate_cannot_have_is_gone() {
        let high = tone(96_000.0, 30_000.0, 0.0, 96_000);
        let (out, _) = run(96_000, 48_000, &high);
        assert!(level(&out[1000..]) < -65.0, "{}", level(&out[1000..]));
    }
}
