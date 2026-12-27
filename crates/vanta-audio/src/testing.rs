//! Sounds for the tests, the same each time.

use std::f32::consts::TAU;

use crate::fft::Fourier;
use crate::level::gain;

/// White noise, `loud` at the most.
pub fn noise(seed: u32, frames: usize, loud: f32) -> Vec<f32> {
    let mut s = seed.max(1);
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    (0..frames).map(|_| next() * loud).collect()
}

/// White noise whose level is `db` (RMS).
pub fn hiss(seed: u32, frames: usize, db: f32) -> Vec<f32> {
    noise(seed, frames, gain(db) * 3f32.sqrt())
}

pub fn tone(rate: f32, hz: f32, db: f32, frames: usize) -> Vec<f32> {
    let step = f64::from(TAU * hz / rate);
    (0..frames)
        .map(|n| gain(db) * (step * n as f64).sin() as f32)
        .collect()
}

/// Something like a voice: the harmonics of a moving 130 Hz, louder near a
/// vowel's two formants, four syllables a second, a second of them and a
/// second of nothing. Its loudest is about `db`.
pub fn voice(rate: f32, frames: usize, db: f32) -> Vec<f32> {
    let mut phase = 0f64;
    let mut out = Vec::with_capacity(frames);
    for n in 0..frames {
        let t = n as f32 / rate;
        let hz = 130.0 + 12.0 * (TAU * 0.7 * t).sin();
        phase += f64::from(hz / rate);
        let near = |f: f32, at: f32, wide: f32| (-((f - at) / wide).powi(2)).exp();
        let mut s = 0.0;
        for h in 1..30 {
            let f = hz * h as f32;
            let much = near(f, 550.0, 300.0) + 0.6 * near(f, 1500.0, 350.0) + 0.02;
            s += much * (std::f64::consts::TAU * phase * f64::from(h)).sin() as f32;
        }
        out.push(s * syllable(t));
    }
    let loudest = out.iter().fold(1e-9f32, |m, s| m.max(s.abs()));
    out.iter_mut().for_each(|s| *s *= gain(db) / loudest);
    out
}

/// How open the mouth of [`voice`] is, `t` seconds in.
pub fn syllable(t: f32) -> f32 {
    if t % 2.0 >= 1.0 {
        return 0.0;
    }
    (std::f32::consts::PI * 4.0 * t).sin().powi(2)
}

/// Somebody types beside the microphone: eight keys a second, each a click
/// as it goes down and a softer one as it comes up. The loudest is `db`.
pub fn keyboard(rate: f32, frames: usize, db: f32) -> Vec<f32> {
    let mut out = vec![0f32; frames];
    let when = noise(41, 8 * (frames as f32 / rate) as usize + 8, 1.0);
    for (key, chance) in when.iter().enumerate() {
        let down = (key as f32 + 0.5 + 0.4 * chance) / 8.0;
        let loud = 0.7 + 0.3 * when[(key * 7 + 3) % when.len()];
        for (after, much) in [(0.0, loud), (0.07, 0.4 * loud)] {
            let from = ((down + after) * rate) as usize;
            let click = noise(key as u32 * 2 + 5, (0.04 * rate) as usize, 1.0);
            let mut last = 0.0;
            for (n, s) in click.iter().enumerate() {
                let t = n as f32 / rate;
                // The switch, bright and short, and the desk under it.
                let bright = (s - last) * (-t / 0.004).exp();
                last = *s;
                let desk = 0.3 * (TAU * 260.0 * t).sin() * (-t / 0.012).exp();
                if let Some(o) = out.get_mut(from + n) {
                    *o += much * (bright + desk);
                }
            }
        }
    }
    let loudest = out.iter().fold(1e-9f32, |m, s| m.max(s.abs()));
    out.iter_mut().for_each(|s| *s *= gain(db) / loudest);
    out
}

/// A fan in the room: air, most of it low, and the hum of its motor. Its
/// level (RMS) is `db`.
pub fn fan(rate: f32, frames: usize, db: f32) -> Vec<f32> {
    let keep = (-TAU * 400.0 / rate).exp();
    let (mut air, mut out) = (0.0, Vec::with_capacity(frames));
    for (n, s) in noise(17, frames, 1.0).into_iter().enumerate() {
        air = s * (1.0 - keep) + air * keep;
        let hum = (TAU * (120.0 * n as f32 / rate).fract()).sin();
        out.push(air + 0.03 * s + 0.03 * hum);
    }
    let much = gain(db - level(&out));
    out.iter_mut().for_each(|s| *s *= much);
    out
}

/// The spectra of a sound: windows of 25.6 ms, each half over the last.
fn spectra(sound: &[f32], rate: f32) -> Vec<Vec<f32>> {
    let wide = (0.0256 * rate) as usize;
    let len = (2 * wide).next_power_of_two();
    let mut fourier = Fourier::new(len);
    let (mut re, mut im) = (vec![0.0; fourier.bins()], vec![0.0; fourier.bins()]);
    let mut all = Vec::new();
    let mut part = vec![0.0; len];
    for from in (0..sound.len().saturating_sub(wide)).step_by(wide / 2) {
        for (n, p) in part.iter_mut().take(wide).enumerate() {
            let hann = 0.5 - 0.5 * (TAU * (n as f32 + 0.5) / wide as f32).cos();
            *p = sound[from + n] * hann;
        }
        fourier.forward(&part, &mut re, &mut im);
        all.push(re.iter().zip(&im).map(|(a, b)| a * a + b * b).collect());
    }
    all
}

/// How well `heard` is understood, 0 to 1, when `clean` is what was said:
/// the short-time objective intelligibility measure (Taal, Hendriks,
/// Heusdens and Jensen, 2011), at the sound's own rate. Both begin at the
/// same moment.
pub fn understood(clean: &[f32], heard: &[f32], rate: f32) -> f32 {
    const BANDS: usize = 15;
    const LONG: usize = 30;
    let len = (2 * (0.0256 * rate) as usize).next_power_of_two();
    let bin = |hz: f32| (hz * len as f32 / rate).round() as usize;
    let bands: Vec<_> = (0..BANDS)
        .map(|j| 150.0 * 2f32.powf(j as f32 / 3.0))
        .map(|hz| bin(hz * 2f32.powf(-1.0 / 6.0))..bin(hz * 2f32.powf(1.0 / 6.0)))
        .collect();
    let (clean, heard) = (spectra(clean, rate), spectra(heard, rate));
    // Where nobody speaks there is nothing to understand.
    let power: Vec<f32> = clean.iter().map(|s| s.iter().sum()).collect();
    let floor = power.iter().fold(0f32, |m, p| m.max(*p)) * 1e-4;
    let spoken: Vec<usize> = (0..clean.len().min(heard.len()))
        .filter(|i| power[*i] > floor)
        .collect();
    let (mut sum, mut count) = (0f64, 0u32);
    for band in &bands {
        let of = |s: &[Vec<f32>]| -> Vec<f32> {
            let band = |i: &usize| s[*i][band.clone()].iter().sum::<f32>().sqrt();
            spoken.iter().map(band).collect()
        };
        let (x, y) = (of(&clean), of(&heard));
        for (x, y) in x.windows(LONG).zip(y.windows(LONG)) {
            let square = |v: &[f32]| v.iter().map(|a| a * a).sum::<f32>();
            let much = (square(x) / square(y).max(1e-20)).sqrt();
            let y: Vec<f32> = y
                .iter()
                .zip(x)
                .map(|(y, x)| (y * much).min(x * (1.0 + gain(15.0))))
                .collect();
            sum += f64::from(alike(x, &y));
            count += 1;
        }
    }
    (sum / f64::from(count.max(1))) as f32
}

/// The correlation of two rows of numbers.
fn alike(x: &[f32], y: &[f32]) -> f32 {
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let (mx, my) = (mean(x), mean(y));
    let (mut xy, mut xx, mut yy) = (0f32, 0f32, 0f32);
    for (a, b) in x.iter().zip(y) {
        let (a, b) = (a - mx, b - my);
        xy += a * b;
        xx += a * a;
        yy += b * b;
    }
    xy / (xx * yy).sqrt().max(1e-20)
}

/// How much a noise tinkles: the kurtosis of its spectrum's power over
/// time, bin by bin (Uemura and others, 2008). Plain noise has 6 and more
/// of a few loud spots among nothing has more: "musical noise".
pub fn tinkle(sound: &[f32], rate: f32) -> f32 {
    let all = spectra(sound, rate);
    let bins = all.first().map_or(0, Vec::len);
    let top = (8000.0 / rate * 2.0 * bins as f32) as usize;
    let mut each: Vec<f32> = (4..top.min(bins))
        .map(|k| {
            let (mut two, mut four) = (0f64, 0f64);
            for s in &all {
                let p = f64::from(s[k]);
                two += p * p;
                four += p * p * p * p;
            }
            (four * all.len() as f64 / (two * two).max(1e-60)) as f32
        })
        .collect();
    each.sort_by(f32::total_cmp);
    each.get(each.len() / 2).copied().unwrap_or(0.0)
}

/// How flat a sound's spectrum is, in decibels: 0 for white noise, far
/// below it for tones.
pub fn flatness(sound: &[f32], rate: f32) -> f32 {
    let all = spectra(sound, rate);
    let bins = all.first().map_or(0, Vec::len);
    let top = ((8000.0 / rate * 2.0 * bins as f32) as usize).min(bins);
    let mean = |k: usize| all.iter().map(|s| s[k]).sum::<f32>() / all.len() as f32 + 1e-20;
    let means: Vec<f32> = (4..top).map(mean).collect();
    let logs = means.iter().map(|m| m.log10()).sum::<f32>() / means.len() as f32;
    10.0 * (logs - (means.iter().sum::<f32>() / means.len() as f32).log10())
}

/// The level (RMS) of a stretch, in decibels.
pub fn level(sound: &[f32]) -> f32 {
    let sum: f64 = sound.iter().map(|s| f64::from(*s).powi(2)).sum();
    10.0 * (sum / sound.len().max(1) as f64).max(1e-14).log10() as f32
}

/// The level of `sound` at `hz` alone (as a sine's RMS), in decibels.
pub fn level_at(sound: &[f32], rate: f32, hz: f32) -> f32 {
    let (mut re, mut im) = (0f64, 0f64);
    let len = sound.len() as f64;
    let mut weight = 0.0;
    for (n, s) in sound.iter().enumerate() {
        let hann = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / len).cos();
        let (sin, cos) =
            (std::f64::consts::TAU * f64::from(hz) * n as f64 / f64::from(rate)).sin_cos();
        re += f64::from(*s) * hann * cos;
        im += f64::from(*s) * hann * sin;
        weight += hann;
    }
    10.0 * (2.0 * (re * re + im * im) / (weight * weight))
        .max(1e-14)
        .log10() as f32
}
