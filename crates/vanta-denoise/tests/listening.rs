//! What the microphone's sound was made for (`06` M8), heard by numbers
//! with the models: a real voice, quiet, beside a keyboard and in a room
//! with a fan, and nothing metallic in what is left. The same for the
//! engine without a model: `vanta-audio/src/listening.rs`.

use std::sync::OnceLock;

use vanta_audio::chain::trim_for;
use vanta_audio::keeper::{at_once, Kind};
use vanta_audio::level::decibels;
use vanta_audio::loudness::Loudness;
use vanta_audio::settings::{Engine, Profile, Settings};
use vanta_audio::testing::{fan, flatness, hiss, level, tinkle, understood};
use vanta_audio::wav::Wav;

const RATE: f32 = 48_000.0;
const SECOND: usize = 48_000;
/// What a call or a stream is made for, LUFS.
const TARGET: f32 = -18.0;
const MODELS: [Engine; 2] = [Engine::Neural, Engine::Light];

/// The noise is alone for four seconds, then somebody speaks, then it is
/// alone again.
const LONG: usize = 17 * SECOND;
const SPEAKS: usize = 4 * SECOND;

fn sound(bytes: &[u8]) -> Vec<f32> {
    let wav = Wav::read(bytes).expect("a sound");
    assert_eq!((wav.rate, wav.channels), (48_000, 1));
    wav.samples
}

/// The voice with nothing beside it; its level while it speaks: -28 dB.
fn voice() -> &'static [f32] {
    static VOICE: OnceLock<Vec<f32>> = OnceLock::new();
    VOICE.get_or_init(|| {
        let said = sound(include_bytes!("sounds/voice.wav"));
        let mut out = vec![0.0; LONG];
        out[SPEAKS..SPEAKS + said.len()].copy_from_slice(&said);
        out
    })
}

/// Somebody types all the while.
fn typing() -> Vec<f32> {
    let keys = sound(include_bytes!("sounds/typing.wav"));
    keys.iter().cycle().take(LONG).copied().collect()
}

fn both(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(a, b)| a + b).collect()
}

fn times(sound: &[f32], db: f32) -> Vec<f32> {
    let much = 10f32.powf(db / 20.0);
    sound.iter().map(|s| s * much).collect()
}

/// `sound` without its beginning, in which the noise is learned, and
/// without the voice.
fn alone(sound: &[f32]) -> Vec<f32> {
    [&sound[2 * SECOND..SPEAKS], &sound[13 * SECOND..]].concat()
}

/// What the effect makes of it, as if nothing were late.
fn through(set: Settings, sound: &[f32]) -> Vec<f32> {
    let kind = Kind {
        rate: SECOND,
        channels: 1,
        block: SECOND / 100,
    };
    let mut out = sound.to_vec();
    at_once(kind, set, vanta_denoise::make, &mut out);
    out
}

fn with(engine: Engine, profile: Profile) -> Settings {
    Settings {
        engine,
        ..profile.settings()
    }
}

fn loudness(sound: &[f32]) -> f32 {
    let mut l = Loudness::new(RATE);
    sound.chunks(480).for_each(|b| l.hear(b, 1));
    l.whole().expect("somebody spoke")
}

/// How well the voice is understood in both.
fn heard(before: &[f32], after: &[f32]) -> (f32, f32) {
    let part = |s: &[f32]| s[SPEAKS..13 * SECOND].to_vec();
    let clean = part(voice());
    (
        understood(&clean, &part(before), RATE),
        understood(&clean, &part(after), RATE),
    )
}

#[test]
fn a_quiet_voice_is_as_loud_as_it_should_be() {
    for engine in MODELS {
        for less in [-20.0, -6.0] {
            let quiet = both(&times(voice(), less), &hiss(3, LONG, -78.0 + less));
            // What "Speak for 5 seconds" does, then "Match -18 LUFS".
            let mut peaks: Vec<f32> = quiet[SPEAKS..SPEAKS + 5 * SECOND]
                .chunks(SECOND / 100)
                .map(|b| decibels(b.iter().fold(0f32, |m, s| m.max(s.abs()))))
                .collect();
            let mut set = with(engine, Profile::Streaming);
            set.trim = trim_for(&mut peaks).expect("a voice");
            let before = loudness(&through(set, &quiet));
            set.output = (TARGET - before).clamp(-24.0, 24.0);
            let after = loudness(&through(set, &quiet));
            println!(
                "{engine:?} {less}: trim {:.1}, {before:.1} -> {after:.1} LUFS",
                set.trim
            );
            assert!((after - TARGET).abs() <= 1.0, "{engine:?} {less}: {after}");
        }
    }
}

/// The gate holds nothing back where a model knows who speaks: it is open
/// before the word is there (`06` M3: "never chops word starts").
#[test]
fn the_beginning_of_a_word_is_whole() {
    let quiet = both(&times(voice(), -12.0), &hiss(3, LONG, -80.0));
    for engine in MODELS {
        let mut set = with(engine, Profile::Streaming);
        set.compressor.on = false;
        let gated = through(set, &quiet);
        set.gate.on = false;
        let whole = through(set, &quiet);
        // Where the voice comes after a silence: the first 30 ms.
        let part = SECOND / 100;
        let loud: Vec<f32> = whole.chunks(part).map(level).collect();
        let begins: Vec<usize> = (30..loud.len() - 3)
            .filter(|n| loud[*n] > -52.0 && loud[n - 30..*n].iter().all(|l| *l < -55.0))
            .collect();
        assert!(!begins.is_empty(), "{engine:?}: no word begins");
        for n in begins {
            let of = |s: &[f32]| level(&s[n * part..(n + 3) * part]);
            let less = of(&whole) - of(&gated);
            println!("{engine:?}: at {:.2} s {less:.2} dB less", n as f32 / 100.0);
            assert!(less < 1.0, "{engine:?}, at {n}: {less}");
        }
    }
}

#[test]
fn a_keyboard_goes_and_the_voice_stays() {
    let noisy = both(voice(), &typing());
    for engine in MODELS {
        let out = through(with(engine, Profile::NoisyRoom), &noisy);
        // Against the voice, as the chain makes that louder.
        let over = |s: &[f32]| level(&s[SPEAKS..12 * SECOND]) - level(&alone(s));
        let less = over(&out) - over(&noisy);
        let (before, after) = heard(&noisy, &out);
        println!("{engine:?}: keys {less:.1} dB less; understood {before:.3} -> {after:.3}");
        assert!(less >= 18.0, "{engine:?}: {less}");
        assert!(after >= before - 0.03, "{engine:?}: {before} -> {after}");
    }
}

#[test]
fn a_fan_is_not_heard() {
    let noisy = both(voice(), &fan(RATE, LONG, -45.0));
    for engine in MODELS {
        for profile in [Profile::Chat, Profile::Streaming, Profile::NoisyRoom] {
            let out = through(with(engine, profile), &noisy);
            let less = level(&alone(&noisy)) - level(&alone(&out));
            let (before, after) = heard(&noisy, &out);
            println!(
                "{engine:?} {profile:?}: fan {less:.1} dB less; \
                 understood {before:.3} -> {after:.3}"
            );
            assert!(less >= 25.0, "{engine:?} {profile:?}: {less}");
            assert!(after >= before - 0.07, "{engine:?} {profile:?}: {after}");
        }
    }
}

/// Only the engine at work: nothing else hides what it leaves. The limits
/// are what the neural engine does at its worst, and a little more
/// (`06` M8).
#[test]
fn what_is_left_of_a_noise_does_not_tinkle() {
    for engine in MODELS {
        for (name, noise) in [
            ("hiss", hiss(9, LONG, -45.0)),
            ("fan", fan(RATE, LONG, -45.0)),
        ] {
            for strength in [0.3, 0.6, 0.9] {
                let set = Settings {
                    on: true,
                    engine,
                    strength,
                    ..Settings::RAW
                };
                let out = through(set, &noise);
                let (was, is) = (&noise[4 * SECOND..], &out[4 * SECOND..]);
                let less = level(was) - level(is);
                let more = tinkle(is, RATE) / tinkle(was, RATE);
                let flat = flatness(is, RATE) - flatness(was, RATE);
                println!(
                    "{engine:?} {name} {strength}: {less:.1} dB less, \
                     tinkle x{more:.2}, flatness {flat:+.1} dB"
                );
                assert!(more < 1.3, "{engine:?} {name} {strength}: {more}");
                assert!(flat > -3.5, "{engine:?} {name} {strength}: {flat}");
            }
        }
    }
}
