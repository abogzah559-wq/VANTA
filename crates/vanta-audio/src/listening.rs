//! What the microphone's sound was made for (`06` M8), heard by numbers: a
//! quiet voice, a voice beside a keyboard, a fan in the room, and nothing
//! metallic. The sounds are made here; the engine is the one without a
//! model.

use crate::chain::{trim_for, Chain};
use crate::level::decibels;
use crate::loudness::Loudness;
use crate::quiet::{limit, Quieting};
use crate::settings::{Engine, Profile, Settings};
use crate::testing::{fan, flatness, hiss, keyboard, level, tinkle, understood, voice};

const RATE: f32 = 48_000.0;
const SECOND: usize = 48_000;
/// What a call or a stream is made for, LUFS.
const TARGET: f32 = -18.0;

/// What comes out of `sound`, as if nothing were late.
fn through(set: Settings, sound: &[f32]) -> Vec<f32> {
    let mut c = Chain::new(RATE, 1, set, None);
    let late = c.delay();
    let mut out = sound.to_vec();
    out.resize(sound.len() + late, 0.0);
    out.chunks_mut(480).for_each(|b| c.block(b));
    out.drain(..late);
    out
}

fn classic(profile: Profile) -> Settings {
    Settings {
        engine: Engine::Classic,
        ..profile.settings()
    }
}

fn both(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(a, b)| a + b).collect()
}

/// The seconds in which [`voice`] speaks, or is silent, after the first
/// four, in which the noise is learned.
fn only(sound: &[f32], speaks: bool) -> Vec<f32> {
    let all = sound.as_chunks::<SECOND>().0.iter().enumerate().skip(4);
    all.filter(|(i, _)| (i % 2 == 0) == speaks)
        // The gate is shut a little after the last word.
        .flat_map(|(_, s)| if speaks { &s[..] } else { &s[SECOND / 2..] })
        .copied()
        .collect()
}

fn loudness(sound: &[f32]) -> f32 {
    let mut l = Loudness::new(RATE);
    sound.chunks(480).for_each(|b| l.hear(b, 1));
    l.whole().expect("somebody spoke")
}

#[test]
fn a_quiet_voice_is_as_loud_as_it_should_be() {
    for profile in Profile::ALL {
        for quiet in [-45.0, -36.0, -24.0] {
            let sound = both(
                &voice(RATE, 16 * SECOND, quiet),
                &hiss(3, 16 * SECOND, quiet - 50.0),
            );
            // What "Speak for 5 seconds" does, then "Match -18 LUFS".
            let mut peaks: Vec<f32> = sound[..5 * SECOND]
                .chunks(SECOND / 100)
                .map(|b| decibels(b.iter().fold(0f32, |m, s| m.max(s.abs()))))
                .collect();
            let mut set = classic(profile);
            set.trim = trim_for(&mut peaks).expect("a voice");
            let before = loudness(&through(set, &sound));
            set.output = (TARGET - before).clamp(-24.0, 24.0);
            let after = loudness(&through(set, &sound));
            println!(
                "{profile:?} {quiet}: trim {}, {before:.1} -> {after:.1} LUFS",
                set.trim
            );
            assert!(
                (after - TARGET).abs() <= 1.0,
                "{profile:?} {quiet}: {after}"
            );
        }
    }
}

#[test]
fn a_keyboard_goes_and_the_voice_stays() {
    let clean = voice(RATE, 16 * SECOND, -12.0);
    let keys = keyboard(RATE, 16 * SECOND, -24.0);
    let room = hiss(5, 16 * SECOND, -65.0);
    let sound = both(&both(&clean, &keys), &room);
    let apart = |s: &[f32]| level(&only(s, true)) - level(&only(s, false));
    // As it comes, too: the keys were still heard with it on a player's PC.
    for (profile, least) in [(Profile::NoisyRoom, 18.0), (Profile::Chat, 15.0)] {
        let out = through(classic(profile), &sound);
        let less = apart(&out) - apart(&sound);
        let (before, after) = (
            understood(&clean, &sound, RATE),
            understood(&clean, &out, RATE),
        );
        println!("{profile:?}: keys {less:.1} dB less; understood {before:.3} -> {after:.3}");
        assert!(less >= least, "{profile:?}: {less}");
        assert!(after >= before - 0.03, "{profile:?}: {before} -> {after}");
    }
}

#[test]
fn a_fan_is_not_heard() {
    let clean = voice(RATE, 16 * SECOND, -12.0);
    let sound = both(&clean, &fan(RATE, 16 * SECOND, -45.0));
    for profile in [Profile::Chat, Profile::Streaming, Profile::NoisyRoom] {
        let out = through(classic(profile), &sound);
        let less = level(&only(&sound, false)) - level(&only(&out, false));
        let (before, after) = (
            understood(&clean, &sound, RATE),
            understood(&clean, &out, RATE),
        );
        println!("{profile:?}: fan {less:.1} dB less; understood {before:.3} -> {after:.3}");
        assert!(less >= 25.0, "{profile:?}: {less}");
        assert!(after >= before - 0.03, "{profile:?}: {before} -> {after}");
    }
}

#[test]
fn what_is_left_of_a_noise_does_not_tinkle() {
    for (name, noise) in [
        ("hiss", hiss(9, 12 * SECOND, -45.0)),
        ("fan", fan(RATE, 12 * SECOND, -45.0)),
    ] {
        for strength in [0.3, 0.6, 0.9] {
            let mut out = noise.clone();
            let mut q = Quieting::new(RATE, 1);
            q.set(limit(strength), &[0.0; crate::quiet::BANDS]);
            out.chunks_mut(480).for_each(|b| q.block(b, 1));
            let (was, is) = (&noise[4 * SECOND..], &out[4 * SECOND..]);
            let more = tinkle(is, RATE) / tinkle(was, RATE);
            let flat = flatness(is, RATE) - flatness(was, RATE);
            println!("{name} {strength}: tinkle x{more:.2}, flatness {flat:+.1} dB");
            assert!(more < 1.2, "{name} {strength}: {more}");
            assert!(flat > -1.0, "{name} {strength}: {flat}");
        }
    }
}

#[test]
fn the_measures_measure() {
    let clean = voice(RATE, 8 * SECOND, -12.0);
    assert!(understood(&clean, &clean, RATE) > 0.999);
    let quieter: Vec<f32> = clean.iter().map(|s| s * 0.1).collect();
    assert!(understood(&clean, &quieter, RATE) > 0.999);
    let noise = hiss(2, 8 * SECOND, -20.0);
    let lost = understood(&clean, &noise, RATE);
    // A little of nothing: the measure leaves what is loud where nobody
    // speaks out.
    assert!(lost < 0.4, "{lost}");
    let some = understood(&clean, &both(&clean, &noise), RATE);
    assert!(some > lost + 0.1 && some < 0.95, "{some}");
    assert!(flatness(&noise, RATE) > -0.5);
    let plain = tinkle(&noise, RATE);
    assert!((4.0..8.0).contains(&plain), "{plain}");
}
