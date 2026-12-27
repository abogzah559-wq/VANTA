//! Noise taken away without a model (`06` M3, "Classic"): spectral
//! subtraction, the noise told from the sound by its minima (R. Martin,
//! "Noise power spectral density estimation based on optimal smoothing and
//! minimum statistics", 2001; I. Cohen's controlled average of them, 2002),
//! and the gains smoothed as Ephraim and Malah do (1984).
//!
//! The spectrum is only looked at. The sound itself goes through a filter
//! of minimum phase that has those gains: it is not held back.

use crate::fft::Fourier;
use crate::level::{gain, keep, within, Ramp};

/// The bands the noise is known in: their centres, Hz, about as wide apart
/// as the ear tells them.
pub const BANDS: usize = 26;
const CENTRES: [f32; BANDS] = [
    50.0, 150.0, 250.0, 350.0, 450.0, 570.0, 700.0, 840.0, 1000.0, 1170.0, 1370.0, 1600.0, 1850.0,
    2150.0, 2500.0, 2900.0, 3400.0, 4000.0, 4800.0, 5800.0, 7000.0, 8500.0, 10_500.0, 13_500.0,
    17_000.0, 20_000.0,
];
/// The bands a voice is heard in.
const SPEECH: std::ops::Range<usize> = 1..18;

/// A room's noise, as it was learned: the power in each band of a sound
/// whose power is 1 for every hertz. The same for every rate.
pub type Room = [f32; BANDS];

/// As far down as the strength goes, decibels (`06` M3).
pub const LEAST: f32 = 6.0;
pub const MOST: f32 = 40.0;

/// How far down noise goes for a strength of 0 to 1.
pub fn limit(strength: f32) -> f32 {
    LEAST + within(strength, 0.0, 1.0, 0.6) * (MOST - LEAST)
}

/// The noise is the least of so many stretches, each so long (s).
const STRETCHES: usize = 8;
const STRETCH: f32 = 0.15;
/// This much over its least, a band holds more than noise.
const MORE: f32 = 4.0;
/// The noise counts for a little more than it is: what it does beyond its
/// mean is not heard.
const OVER: f32 = 1.5;

/// The frames from one step between two filters to the next.
const STEP: usize = 8;

/// What is known of one band.
#[derive(Debug, Clone, Copy, Default)]
struct Band {
    smooth: f32,
    least: f32,
    stretches: [f32; STRETCHES],
    noise: f32,
    /// What the last look left of the sound over the noise.
    left: f32,
    gain: f32,
}

/// Which band a bin belongs to, and how much of it to the next one.
#[derive(Debug, Clone, Copy)]
struct Place {
    band: usize,
    next: f32,
}

/// Noise suppression at work.
#[derive(Debug, Clone)]
pub struct Quieting {
    channels: usize,
    hop: usize,
    fourier: Fourier,
    window: Vec<f32>,
    /// The last of the sound, a stretch for each channel, twice over: a
    /// whole window is always in one piece.
    last: Vec<Vec<f32>>,
    at: usize,
    come: usize,
    /// For the transform.
    frame: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
    power: Vec<f32>,
    places: Vec<Place>,
    /// What a band's sum is divided by for its power in a hertz.
    whole: [f32; BANDS],
    bands: [Band; BANDS],
    looks: u32,
    stretch: u32,
    keep_smooth: f32,
    keep_noise: f32,
    keep_left: f32,
    keep_voice: f32,
    voice: f32,
    room: Room,
    limit: Ramp,
    /// The filter's numbers, the newest sample's last: now, and after this
    /// hop.
    now: Vec<f32>,
    then: Vec<f32>,
    mixed: Vec<f32>,
    learning: Option<(Room, u32)>,
}

impl Quieting {
    pub fn new(rate: f32, channels: usize) -> Quieting {
        let len = if rate > 50_000.0 { 1024 } else { 512 };
        let hop = len / 4;
        let fourier = Fourier::new(len);
        let bins = fourier.bins();
        // It rises slowly and falls fast: the newest of the sound counts.
        let rise = len - hop;
        let window: Vec<f32> = (0..len)
            .map(|n| {
                let part = if n < rise {
                    (n as f32 + 0.5) / rise as f32
                } else {
                    (len as f32 - n as f32 - 0.5) / hop as f32
                };
                (std::f32::consts::FRAC_PI_2 * part).sin().powi(2)
            })
            .collect();
        let places: Vec<Place> = (0..bins)
            .map(|k| {
                let hz = k as f32 * rate / len as f32;
                let band = CENTRES.iter().rposition(|c| *c <= hz).unwrap_or(0);
                let next = CENTRES.get(band + 1).map_or(0.0, |n| {
                    ((hz - CENTRES[band]) / (n - CENTRES[band])).clamp(0.0, 1.0)
                });
                Place { band, next }
            })
            .collect();
        let energy: f32 = window.iter().map(|w| w * w).sum();
        let mut whole = [0f32; BANDS];
        for p in &places {
            whole[p.band] += 1.0 - p.next;
            if p.next > 0.0 {
                whole[p.band + 1] += p.next;
            }
        }
        let looks = rate / hop as f32;
        let taps = len / 2;
        let mut through = vec![0.0; taps];
        through[taps - 1] = 1.0;
        Quieting {
            channels,
            hop,
            window,
            last: vec![vec![0.0; 2 * len]; channels],
            at: 0,
            come: 0,
            frame: vec![0.0; len],
            re: vec![0.0; bins],
            im: vec![0.0; bins],
            power: vec![0.0; bins],
            places,
            whole: whole.map(|w| w * energy * rate * 0.5),
            bands: [Band {
                gain: 1.0,
                ..Band::default()
            }; BANDS],
            looks: 0,
            stretch: (STRETCH * looks).round() as u32,
            keep_smooth: keep(30.0, looks),
            keep_noise: keep(250.0, looks),
            keep_left: keep(35.0, looks),
            keep_voice: keep(60.0, looks),
            voice: 0.0,
            room: [0.0; BANDS],
            limit: Ramp::at(0.0),
            now: through.clone(),
            mixed: through.clone(),
            then: through,
            fourier,
            learning: None,
        }
    }

    /// How far down noise goes, decibels (0: not at all), and what was
    /// learned of the room (zeroes: nothing).
    pub fn set(&mut self, limit: f32, room: &Room) {
        // One look is a hop: some of them make the 20 ms.
        self.limit.go(limit, 8);
        self.room = *room;
    }

    /// It takes nothing away, and has let go of the sound.
    pub fn rests(&self) -> bool {
        self.limit.rests_at(0.0)
    }

    /// Begins anew: what it knew of the noise is old.
    pub fn forget(&mut self) {
        self.looks = 0;
        self.voice = 0.0;
    }

    /// Listens to the room: what it is like until [`Quieting::learned`].
    pub fn learn(&mut self) {
        self.learning = Some(([0.0; BANDS], 0));
    }

    /// The room since [`Quieting::learn`]; nobody may have spoken.
    pub fn learned(&mut self) -> Option<Room> {
        let (sum, looks) = self.learning.take()?;
        (looks > 0).then(|| sum.map(|s| s / looks as f32))
    }

    /// How sure it is that somebody speaks, 0 to 1.
    pub fn voice(&self) -> f32 {
        self.voice
    }

    /// The noise's level over all bands, decibels; as a sample's RMS.
    pub fn noise(&self) -> f32 {
        let wide = |i: usize| {
            let low = if i == 0 {
                0.0
            } else {
                (CENTRES[i - 1] + CENTRES[i]) / 2.0
            };
            let high = CENTRES
                .get(i + 1)
                .map_or(CENTRES[i], |n| (n + CENTRES[i]) / 2.0);
            high - low
        };
        let sum: f32 = self
            .bands
            .iter()
            .enumerate()
            .map(|(i, b)| b.noise * wide(i))
            .sum();
        crate::level::decibels(sum.sqrt())
    }

    /// A block of interleaved frames.
    pub fn block(&mut self, sound: &mut [f32], channels: usize) {
        let off = self.limit.rests_at(0.0);
        let len = self.window.len();
        let taps = self.now.len();
        for frame in sound.chunks_exact_mut(channels) {
            if !off && self.come.is_multiple_of(STEP) {
                // From one filter to the next in small steps.
                let part = (self.come + STEP / 2) as f32 / self.hop as f32;
                let both = self.now.iter().zip(&self.then);
                for (m, (a, b)) in self.mixed.iter_mut().zip(both) {
                    *m = a + part * (b - a);
                }
            }
            for (last, s) in self.last.iter_mut().zip(frame.iter_mut()) {
                last[self.at] = *s;
                last[self.at + len] = *s;
                if !off {
                    let end = self.at + len + 1;
                    *s = filtered(&self.mixed, &last[end - taps..end]);
                }
            }
            self.at = (self.at + 1) % len;
            self.come += 1;
            if self.come == self.hop {
                self.come = 0;
                self.look();
            }
        }
    }

    /// After every hop: what is noise, and the filter for the next one.
    fn look(&mut self) {
        let len = self.window.len();
        self.power.fill(0.0);
        for c in 0..self.channels {
            let whole = &self.last[c][self.at..self.at + len];
            for (f, (s, w)) in self.frame.iter_mut().zip(whole.iter().zip(&self.window)) {
                *f = s * w;
            }
            self.fourier
                .forward(&self.frame, &mut self.re, &mut self.im);
            for (p, (re, im)) in self.power.iter_mut().zip(self.re.iter().zip(&self.im)) {
                *p += (re * re + im * im) / self.channels as f32;
            }
        }
        let mut powers = [0f32; BANDS];
        for (p, place) in self.power.iter().zip(&self.places) {
            powers[place.band] += p * (1.0 - place.next);
            if place.next > 0.0 {
                powers[place.band + 1] += p * place.next;
            }
        }
        for (p, whole) in powers.iter_mut().zip(&self.whole) {
            *p = (*p / whole).max(1e-20);
        }
        if let Some((sum, looks)) = &mut self.learning {
            sum.iter_mut().zip(&powers).for_each(|(s, p)| *s += p);
            *looks += 1;
        }
        self.tell(&powers);
        let least = gain(-self.limit.step());
        let was = std::mem::replace(&mut self.now, std::mem::take(&mut self.then));
        self.then = was;
        if !(self.limit.rests_at(0.0)) {
            self.shape(least);
        } else {
            self.then.fill(0.0);
            if let Some(last) = self.then.last_mut() {
                *last = 1.0;
            }
        }
    }

    /// The gain of every band for this look's `powers`.
    fn tell(&mut self, powers: &Room) {
        let fresh = self.looks.is_multiple_of(self.stretch.max(1));
        let which = (self.looks / self.stretch.max(1)) as usize % STRETCHES;
        // Nothing is known at first: all there is counts as noise.
        let first = self.looks < 8;
        self.looks = self.looks.wrapping_add(1);
        let mut sum = 0.0;
        for (i, (b, p)) in self.bands.iter_mut().zip(powers).enumerate() {
            if first {
                b.smooth = if fresh {
                    *p
                } else {
                    b.smooth + (p - b.smooth) * 0.3
                };
                b.stretches = [b.smooth; STRETCHES];
                b.noise = b.smooth;
            }
            b.smooth = p + self.keep_smooth * (b.smooth - p);
            b.stretches[which] = if fresh {
                b.smooth
            } else {
                b.stretches[which].min(b.smooth)
            };
            b.least = b.stretches.iter().copied().fold(f32::MAX, f32::min);
            if b.smooth <= MORE * b.least {
                b.noise = p + self.keep_noise * (b.noise - p);
            }
            b.noise = b.noise.max(b.least);
            let noise = OVER * b.noise.max(self.room[i]);
            let over = (p / noise - 1.0).max(0.0);
            let known = self.keep_left * b.left + (1.0 - self.keep_left) * over;
            b.gain = known / (1.0 + known);
            b.left = b.gain * b.gain * p / noise;
            if SPEECH.contains(&i) {
                sum += (1.0 + known).ln();
            }
        }
        // Decibels over the noise, the mean of a voice's bands.
        let mean = sum / SPEECH.len() as f32 * 4.343;
        let voice = ((mean - 1.0) / 3.0).clamp(0.0, 1.0);
        self.voice = voice.max(voice + self.keep_voice * (self.voice - voice));
    }

    /// The filter of minimum phase with the bands' gains, none under
    /// `least`, into `then`.
    fn shape(&mut self, least: f32) {
        let (len, half) = (self.frame.len(), self.frame.len() / 2);
        let mut levels = [0f32; BANDS];
        for (l, b) in levels.iter_mut().zip(&self.bands) {
            // Where nobody speaks what is left of the noise is even.
            let g = b.gain * (0.3 + 0.7 * self.voice);
            *l = g.max(least).ln();
        }
        for (re, p) in self.re.iter_mut().zip(&self.places) {
            let next = levels[(p.band + 1).min(BANDS - 1)];
            *re = levels[p.band] + p.next * (next - levels[p.band]);
        }
        self.im.fill(0.0);
        // The cepstrum folded onto its first half makes it causal.
        self.fourier.inverse(&self.re, &self.im, &mut self.frame);
        for n in 1..half {
            self.frame[n] *= 2.0;
            self.frame[len - n] = 0.0;
        }
        self.fourier
            .forward(&self.frame, &mut self.re, &mut self.im);
        for (re, im) in self.re.iter_mut().zip(&mut self.im) {
            let (sin, cos) = im.sin_cos();
            let size = re.exp();
            (*re, *im) = (size * cos, size * sin);
        }
        self.fourier.inverse(&self.re, &self.im, &mut self.frame);
        let taps = self.then.len();
        let fade = taps / 4;
        for (n, h) in self.frame[..taps].iter().enumerate() {
            let left = (taps - n) as f32 / fade as f32;
            self.then[taps - 1 - n] = h * left.min(1.0);
        }
    }
}

/// A filter's answer to what was heard, both of a length that is a multiple
/// of eight.
fn filtered(filter: &[f32], heard: &[f32]) -> f32 {
    // Eight at once: the processor does them so.
    let mut sums = [0f32; 8];
    for (f, h) in filter
        .as_chunks::<8>()
        .0
        .iter()
        .zip(heard.as_chunks::<8>().0)
    {
        for i in 0..8 {
            sums[i] += f[i] * h[i];
        }
    }
    sums.iter().sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{hiss, level, voice};

    const RATE: f32 = 48_000.0;
    const SECOND: usize = 48_000;

    fn run(q: &mut Quieting, sound: &[f32]) -> Vec<f32> {
        let mut out = sound.to_vec();
        out.chunks_mut(480).for_each(|b| q.block(b, 1));
        out
    }

    fn quiet(limit: f32) -> Quieting {
        let mut q = Quieting::new(RATE, 1);
        q.set(limit, &[0.0; BANDS]);
        q
    }

    #[test]
    fn turned_off_it_changes_nothing_and_still_listens() {
        let sound = hiss(5, 3 * SECOND, -50.0);
        let mut q = quiet(0.0);
        assert_eq!(run(&mut q, &sound), sound);
        assert!((q.noise() + 50.0).abs() < 1.5, "{}", q.noise());
    }

    #[test]
    fn steady_noise_goes_down_by_the_limit() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for db in [12.0, 24.0, 40.0] {
                let mut q = Quieting::new(rate, 1);
                q.set(db, &[0.0; BANDS]);
                let second = rate as usize;
                let sound = hiss(9, 4 * second, -45.0);
                let out = run(&mut q, &sound);
                let down = level(&sound[2 * second..]) - level(&out[2 * second..]);
                assert!((down - db).abs() < 3.0, "{rate} {db}: {down}");
            }
        }
    }

    #[test]
    fn a_voice_stays_and_the_noise_between_its_words_goes() {
        let clean = voice(RATE, 8 * SECOND, -12.0);
        let noise = hiss(3, 8 * SECOND, -48.0);
        let sound: Vec<f32> = clean.iter().zip(&noise).map(|(a, b)| a + b).collect();
        let mut q = quiet(24.0);
        let out = run(&mut q, &sound);
        // A second it speaks, then a second it does not.
        let speech = 6 * SECOND..7 * SECOND;
        let pause = 7 * SECOND + SECOND / 4..8 * SECOND;
        let (was, is) = (level(&clean[speech.clone()]), level(&out[speech.clone()]));
        assert!((was - is).abs() < 0.7, "the voice: {was} {is}");
        let down = level(&sound[pause.clone()]) - level(&out[pause]);
        assert!(down > 20.0, "the pause: {down}");
        // It comes out when it came in: the two are most alike with no
        // delay between them.
        let alike = |late: usize| -> f32 {
            let (a, b) = (
                &clean[speech.clone()],
                &out[speech.start + late..speech.end + late],
            );
            a.iter().zip(b).map(|(a, b)| a * b).sum()
        };
        let best = (0..200)
            .max_by(|a, b| alike(*a).total_cmp(&alike(*b)))
            .unwrap();
        assert!(best <= 8, "{best} frames late");
    }

    #[test]
    fn it_knows_when_somebody_speaks() {
        let clean = voice(RATE, 8 * SECOND, -20.0);
        let noise = hiss(3, 8 * SECOND, -55.0);
        let mut sound: Vec<f32> = clean.iter().zip(&noise).map(|(a, b)| a + b).collect();
        let mut q = quiet(24.0);
        let (mut said, mut silent) = (vec![], vec![]);
        for (i, block) in sound.chunks_mut(480).enumerate() {
            q.block(block, 1);
            let t = (i + 1) as f32 / 100.0;
            if t > 4.0 && crate::testing::syllable(t) > 0.5 {
                said.push(q.voice());
            } else if t > 4.0 && t % 2.0 > 1.4 {
                silent.push(q.voice());
            }
        }
        assert!(said.iter().all(|v| *v > 0.5), "{said:?}");
        assert!(silent.iter().all(|v| *v < 0.3), "{silent:?}");
    }

    #[test]
    fn a_room_learned_is_quiet_from_the_first_moment() {
        let noise = hiss(3, 4 * SECOND, -45.0);
        let mut q = quiet(0.0);
        q.learn();
        run(&mut q, &noise[..3 * SECOND]);
        let room = q.learned().expect("a room");
        // It begins while somebody speaks: without the room, some of the
        // noise is taken for the voice's.
        let clean = voice(RATE, 2 * SECOND, -12.0);
        let mut q = quiet(24.0);
        q.set(24.0, &room);
        let sound: Vec<f32> = clean.iter().zip(&noise).map(|(a, b)| a + b).collect();
        let out = run(&mut q, &sound);
        let pause = SECOND + SECOND / 8..SECOND + SECOND / 4;
        let down = level(&sound[pause.clone()]) - level(&out[pause]);
        assert!(down > 18.0, "{down}");
    }

    #[test]
    fn both_channels_go_down_together() {
        let (a, b) = (voice(RATE, 4 * SECOND, -12.0), hiss(3, 4 * SECOND, -50.0));
        let mut sound: Vec<f32> = a
            .iter()
            .zip(&b)
            .flat_map(|(a, b)| [a + b, 0.5 * (a + b)])
            .collect();
        let mut q = Quieting::new(RATE, 2);
        q.set(24.0, &[0.0; BANDS]);
        sound.chunks_mut(960).for_each(|b| q.block(b, 2));
        for two in sound.as_chunks::<2>().0 {
            assert!((two[0] - 2.0 * two[1]).abs() < 1e-5);
        }
    }
}
