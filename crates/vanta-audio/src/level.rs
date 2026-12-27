//! Levels in decibels, and a number that moves to another one without a
//! step (`06` M2: 20 ms, so that nobody hears a slider move).

/// The quietest level told; below it there is nothing to hear.
pub const SILENCE: f32 = -120.0;

/// The decibels of a doubling.
const DOUBLE: f32 = 6.020_6;

/// What `db` multiplies a sample by. For every sample of the sound: a few
/// products, no call.
pub fn gain(db: f32) -> f32 {
    let twos = (db / DOUBLE).clamp(-120.0, 120.0);
    let whole = twos.round_ties_even();
    let x = (twos - whole) * std::f32::consts::LN_2;
    // e^x for less than half a doubling.
    let part = 1.0 + x * (1.0 + x * (0.5 + x * (1.0 / 6.0 + x * (1.0 / 24.0 + x / 120.0))));
    // Two to the whole part, written as a float is.
    part * f32::from_bits(((whole as i32 + 127) as u32) << 23)
}

/// The level of a sample, or of a peak: 1.0 is 0 dB.
pub fn decibels(sample: f32) -> f32 {
    // A silence is no infinity.
    let bits = sample.abs().max(1e-6).to_bits();
    // The number is `m` times two to the `e`, `m` around one.
    let shift = bits.wrapping_sub(std::f32::consts::FRAC_1_SQRT_2.to_bits()) & 0xFF80_0000;
    let e = (shift as i32 >> 23) as f32;
    let m = f32::from_bits(bits.wrapping_sub(shift));
    let t = (m - 1.0) / (m + 1.0);
    let square = t * t;
    let ln = 2.0 * t * (1.0 + square * (1.0 / 3.0 + square * (0.2 + square / 7.0)));
    (DOUBLE * (e + ln * std::f32::consts::LOG2_E)).max(SILENCE)
}

/// `value` within its range; what is no number is `otherwise`. The other
/// side of the shared page may write anything.
pub fn within(value: f32, least: f32, most: f32, otherwise: f32) -> f32 {
    if value.is_finite() {
        value.clamp(least, most)
    } else {
        otherwise
    }
}

/// The sample that went into `line` as long ago as the line is, for the one
/// that comes; a line without length holds nothing back.
pub fn held(line: &mut [f32], at: &mut usize, sample: f32) -> f32 {
    let long = line.len();
    let Some(kept) = line.get_mut(*at) else {
        return sample;
    };
    *at = if *at + 1 == long { 0 } else { *at + 1 };
    std::mem::replace(kept, sample)
}

/// How much of the way a smoothed value keeps in one frame, when it is to
/// cover 63 % of a step in `ms`.
pub fn keep(ms: f32, rate: f32) -> f32 {
    if ms <= 0.0 {
        return 0.0;
    }
    (-1000.0 / (ms * rate)).exp()
}

/// A number on its way to another, in equal steps.
#[derive(Debug, Clone, Copy)]
pub struct Ramp {
    now: f32,
    aim: f32,
    step: f32,
    left: u32,
}

impl Ramp {
    pub fn at(value: f32) -> Ramp {
        Ramp {
            now: value,
            aim: value,
            step: 0.0,
            left: 0,
        }
    }

    /// Goes to `aim` within `frames` from now; one asked for again keeps
    /// its pace.
    pub fn go(&mut self, aim: f32, frames: u32) {
        if aim == self.aim {
            return;
        }
        self.aim = aim;
        self.left = frames.max(1);
        self.step = (aim - self.now) / self.left as f32;
    }

    /// The value for the next frame.
    pub fn step(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            // The last one is the aim itself: nothing adds up beside it.
            self.now = if self.left == 0 {
                self.aim
            } else {
                self.now + self.step
            };
        }
        self.now
    }

    pub fn aim(&self) -> f32 {
        self.aim
    }

    /// It is there, and that is `value`.
    pub fn rests_at(&self, value: f32) -> bool {
        self.left == 0 && self.now == value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_there_and_back() {
        for i in -1190..=900 {
            let db = i as f32 / 10.0;
            let says = 10f64.powf(f64::from(db) / 20.0);
            assert!((f64::from(gain(db)) / says - 1.0).abs() < 1e-5, "{db}");
            assert!((decibels(gain(db)) - db).abs() < 0.001, "{db}");
        }
        assert_eq!((gain(0.0), decibels(1.0)), (1.0, 0.0));
        assert_eq!(gain(f32::NEG_INFINITY), gain(-1000.0));
        assert!((decibels(0.0) - SILENCE).abs() < 0.001);
        assert_eq!(within(f32::NAN, 0.0, 1.0, 0.5), 0.5);
        assert_eq!(within(f32::INFINITY, 0.0, 1.0, 0.5), 0.5);
        assert_eq!(within(3.0, 0.0, 1.0, 0.5), 1.0);
    }

    #[test]
    fn a_ramp_takes_its_frames_and_ends_where_it_should() {
        let mut r = Ramp::at(0.0);
        r.go(1.0, 960);
        let mut last = 0.0;
        for _ in 0..960 {
            let v = r.step();
            assert!(v >= last && v - last < 0.0011, "{last} {v}");
            last = v;
        }
        assert!(r.rests_at(1.0));
        assert_eq!(r.step(), 1.0);
    }
}
