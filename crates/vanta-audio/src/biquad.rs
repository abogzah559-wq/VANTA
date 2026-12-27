//! Filters of the second order, from Robert Bristow-Johnson's "Audio EQ
//! Cookbook", run as the transposed direct form II with 64-bit state (a
//! low, narrow filter at 96 kHz has no noise of its own to hear).
//!
//! A filter moves to another setting over some frames, its numbers in
//! equal steps. Every filter between two stable ones is stable too: the
//! pairs (a1, a2) of the stable ones are a triangle.

use std::f64::consts::TAU;

use crate::level::Ramp;

/// The most channels there are.
pub const CHANNELS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    Bell,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    Notch,
}

/// A filter's numbers, `a0` made 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coefficients {
    pub b: [f64; 3],
    pub a: [f64; 2],
}

impl Coefficients {
    /// The sound as it comes.
    pub const THROUGH: Coefficients = Coefficients {
        b: [1.0, 0.0, 0.0],
        a: [0.0, 0.0],
    };

    /// `db` counts for the bell and the shelves only.
    pub fn new(shape: Shape, rate: f64, hz: f64, q: f64, db: f64) -> Coefficients {
        // Half the rate is the end of what there is: near it the formulas
        // break down.
        let hz = hz.clamp(5.0, rate * 0.49);
        let q = q.clamp(0.05, 50.0);
        let amount = 10f64.powf(db / 40.0);
        let (sin, cos) = (TAU * hz / rate).sin_cos();
        let alpha = sin / (2.0 * q);
        let (b, a) = match shape {
            Shape::Bell => (
                [1.0 + alpha * amount, -2.0 * cos, 1.0 - alpha * amount],
                [1.0 + alpha / amount, -2.0 * cos, 1.0 - alpha / amount],
            ),
            Shape::LowPass => (
                [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            Shape::HighPass => (
                [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            Shape::Notch => (
                [1.0, -2.0 * cos, 1.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            Shape::LowShelf | Shape::HighShelf => {
                // The high shelf is the low one mirrored.
                let c = if shape == Shape::LowShelf { cos } else { -cos };
                let (more, less) = (amount + 1.0, amount - 1.0);
                let root = 2.0 * amount.sqrt() * alpha;
                let sign = if shape == Shape::LowShelf { 1.0 } else { -1.0 };
                (
                    [
                        amount * (more - less * c + root),
                        sign * 2.0 * amount * (less - more * c),
                        amount * (more - less * c - root),
                    ],
                    [
                        more + less * c + root,
                        sign * -2.0 * (less + more * c),
                        more + less * c - root,
                    ],
                )
            }
        };
        Coefficients {
            b: b.map(|v| v / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
        }
    }

    /// Only what is around `hz`, which passes whole and in time: the sound
    /// without a part of this is a bell's cut, as deep as that part.
    pub fn band(rate: f64, hz: f64, q: f64) -> Coefficients {
        let (sin, cos) = (TAU * hz.clamp(5.0, rate * 0.49) / rate).sin_cos();
        let alpha = sin / (2.0 * q.clamp(0.05, 50.0));
        let a0 = 1.0 + alpha;
        Coefficients {
            b: [alpha / a0, 0.0, -alpha / a0],
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
        }
    }

    /// What it does to the level of a tone of `hz`, in decibels.
    pub fn decibels_at(&self, rate: f64, hz: f64) -> f64 {
        let w = TAU * hz / rate;
        let part = |c: [f64; 3]| {
            let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
            let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
            re * re + im * im
        };
        let (up, down) = (part(self.b), part([1.0, self.a[0], self.a[1]]));
        10.0 * (up.max(1e-30) / down).log10()
    }

    fn numbers(&self) -> [f64; 5] {
        [self.b[0], self.b[1], self.b[2], self.a[0], self.a[1]]
    }
}

/// A filter at work on up to [`CHANNELS`] channels.
#[derive(Debug, Clone)]
pub struct Biquad {
    now: [f64; 5],
    step: [f64; 5],
    aim: Coefficients,
    left: u32,
    state: [[f64; 2]; CHANNELS],
}

impl Default for Biquad {
    fn default() -> Self {
        Biquad::new(Coefficients::THROUGH)
    }
}

impl Biquad {
    pub fn new(c: Coefficients) -> Biquad {
        Biquad {
            now: c.numbers(),
            step: [0.0; 5],
            aim: c,
            left: 0,
            state: [[0.0; 2]; CHANNELS],
        }
    }

    /// Becomes the filter `c` over `frames`.
    pub fn go(&mut self, c: Coefficients, frames: u32) {
        if c == self.aim {
            return;
        }
        self.aim = c;
        self.left = frames.max(1);
        let aim = c.numbers();
        for (i, step) in self.step.iter_mut().enumerate() {
            *step = (aim[i] - self.now[i]) / f64::from(self.left);
        }
    }

    /// It does nothing to the sound, and has nothing left of what came.
    pub fn rests(&self) -> bool {
        self.left == 0 && self.aim == Coefficients::THROUGH
    }

    pub fn forget(&mut self) {
        self.state = [[0.0; 2]; CHANNELS];
    }

    /// Moves to the next frame's numbers; then [`Biquad::run`] once for
    /// each channel.
    pub fn advance(&mut self) {
        if self.left == 0 {
            return;
        }
        self.left -= 1;
        if self.left == 0 {
            self.now = self.aim.numbers();
        } else {
            for (now, step) in self.now.iter_mut().zip(self.step) {
                *now += step;
            }
        }
    }

    /// One sample of `channel`.
    pub fn run(&mut self, channel: usize, x: f64) -> f64 {
        let [b0, b1, b2, a1, a2] = self.now;
        let z = &mut self.state[channel];
        let y = b0 * x + z[0];
        z[0] = b1 * x - a1 * y + z[1];
        z[1] = b2 * x - a2 * y;
        y
    }

    /// A block of interleaved frames.
    pub fn block(&mut self, sound: &mut [f32], channels: usize) {
        if self.rests() {
            self.forget();
            return;
        }
        for frame in sound.chunks_exact_mut(channels) {
            self.advance();
            for (c, s) in frame.iter_mut().enumerate().take(CHANNELS) {
                *s = self.run(c, f64::from(*s)) as f32;
            }
        }
    }
}

/// A filter that is there or not. It begins as if nothing had come before:
/// what it takes away it takes away little by little. When it goes, the
/// sound without it comes in over the frames given.
#[derive(Debug, Clone)]
pub struct Faded {
    filter: Biquad,
    mix: Ramp,
}

impl Default for Faded {
    fn default() -> Self {
        Faded {
            filter: Biquad::default(),
            mix: Ramp::at(0.0),
        }
    }
}

impl Faded {
    /// Another filter over `frames`; none takes it away.
    pub fn go(&mut self, to: Option<Coefficients>, frames: u32) {
        match to {
            Some(c) if self.mix.rests_at(0.0) => {
                self.filter = Biquad::new(c);
                self.mix.go(1.0, frames);
            }
            Some(c) => {
                self.filter.go(c, frames);
                self.mix.go(1.0, frames);
            }
            None => self.mix.go(0.0, frames),
        }
    }

    /// A block of interleaved frames.
    pub fn block(&mut self, sound: &mut [f32], channels: usize) {
        if self.mix.rests_at(0.0) {
            return;
        }
        for frame in sound.chunks_exact_mut(channels) {
            self.filter.advance();
            let mix = self.mix.step();
            for (c, s) in frame.iter_mut().enumerate().take(CHANNELS) {
                let y = self.filter.run(c, f64::from(*s)) as f32;
                *s += mix * (y - *s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a filter really does to a tone, once it has settled.
    fn measured(c: Coefficients, rate: f64, hz: f64) -> f64 {
        let mut f = Biquad::new(c);
        let (settle, count) = (rate as usize, rate as usize);
        let (mut input, mut output) = (0.0, 0.0);
        for n in 0..settle + count {
            let x = (TAU * hz * n as f64 / rate).sin();
            let y = f.run(0, x);
            if n >= settle {
                input += x * x;
                output += y * y;
            }
        }
        10.0 * (output / input).log10()
    }

    #[test]
    fn the_sound_is_what_the_formula_says() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for shape in [
                Shape::Bell,
                Shape::LowShelf,
                Shape::HighShelf,
                Shape::LowPass,
                Shape::HighPass,
            ] {
                let c = Coefficients::new(shape, rate, 1000.0, 0.9, 6.0);
                for hz in [250.0, 1000.0, 4000.0] {
                    let (is, says) = (measured(c, rate, hz), c.decibels_at(rate, hz));
                    assert!(
                        (is - says).abs() < 0.05,
                        "{shape:?} {rate} {hz}: {is} {says}"
                    );
                }
            }
        }
    }

    #[test]
    fn each_shape_does_what_it_is_for() {
        let at = |shape, db, hz| {
            Coefficients::new(shape, 48_000.0, 1000.0, std::f64::consts::FRAC_1_SQRT_2, db)
                .decibels_at(48_000.0, hz)
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 0.1, "{a} {b}");
        for db in [-12.0, -3.0, 5.0, 12.0] {
            near(at(Shape::Bell, db, 1000.0), db);
            near(at(Shape::Bell, db, 20.0), 0.0);
            near(at(Shape::LowShelf, db, 20.0), db);
            near(at(Shape::LowShelf, db, 1000.0), db / 2.0);
            near(at(Shape::LowShelf, db, 20_000.0), 0.0);
            near(at(Shape::HighShelf, db, 22_000.0), db);
            near(at(Shape::HighShelf, db, 1000.0), db / 2.0);
            near(at(Shape::HighShelf, db, 20.0), 0.0);
        }
        near(at(Shape::HighPass, 0.0, 1000.0), -3.01);
        near(at(Shape::HighPass, 0.0, 100.0), -40.0);
        near(at(Shape::LowPass, 0.0, 1000.0), -3.01);
        assert!(at(Shape::Notch, 0.0, 1000.0) < -100.0);
        near(at(Shape::Notch, 0.0, 50.0), 0.0);
    }

    #[test]
    fn moving_from_one_filter_to_another_never_runs_away() {
        let rate = 48_000.0;
        let mut f = Biquad::new(Coefficients::new(Shape::HighPass, rate, 20.0, 30.0, 0.0));
        let mut most = 0f64;
        for (i, hz) in [18_000.0, 30.0, 12_000.0, 80.0].into_iter().enumerate() {
            let shape = if i % 2 == 0 {
                Shape::Notch
            } else {
                Shape::Bell
            };
            f.go(Coefficients::new(shape, rate, hz, 20.0, 12.0), 960);
            for n in 0..4800 {
                f.advance();
                most = most.max(f.run(0, (n as f64 * 0.3).sin() * 0.5).abs());
            }
        }
        assert!(most < 8.0, "{most}");
        f.go(Coefficients::THROUGH, 960);
        for _ in 0..960 {
            f.advance();
            f.run(0, 0.0);
        }
        assert!(f.rests());
    }
}
