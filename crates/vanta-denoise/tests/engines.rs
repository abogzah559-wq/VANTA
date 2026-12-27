//! Each model by itself, without the chain around it.

use vanta_audio::aside::{self, HOP};
use vanta_audio::keeper::Made;
use vanta_audio::settings::Engine;
use vanta_audio::testing::{hiss, level, understood};
use vanta_audio::wav::Wav;

const MODELS: [Engine; 2] = [Engine::Neural, Engine::Light];

fn model(engine: Engine) -> Box<dyn aside::Engine> {
    match vanta_denoise::make(engine).expect("a model") {
        Made::Aside(model) => model,
        Made::Here(model) => model,
    }
}

/// What the model makes of `sound`, and how sure of a voice each hop is.
fn through(model: &mut dyn aside::Engine, sound: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let (mut out, mut sure) = (Vec::new(), Vec::new());
    for hop in sound.as_chunks::<HOP>().0 {
        let mut clean = [0.0; HOP];
        sure.push(model.hop(hop, &mut clean));
        out.extend(clean);
    }
    (out, sure)
}

fn voice() -> Vec<f32> {
    let wav = Wav::read(include_bytes!("sounds/voice.wav"));
    wav.expect("a sound").samples
}

#[test]
fn only_a_model_is_made() {
    assert!(vanta_denoise::make(Engine::Off).is_none());
    assert!(vanta_denoise::make(Engine::Classic).is_none());
}

/// A voice with nothing beside it stays what it is, as late as the model
/// says; and it knows it for one.
#[test]
fn a_clean_voice_stays_and_comes_when_it_should() {
    let said = voice();
    for engine in MODELS {
        let mut model = model(engine);
        let late = model.delay();
        assert_eq!(late % HOP, 0);
        let mut sound = said.clone();
        sound.resize(said.len() + late, 0.0);
        let (out, sure) = through(&mut *model, &sound);
        let out = &out[late..];
        let said = &said[..out.len()];
        let clear = understood(said, out, 48_000.0);
        let less = level(said) - level(out);
        let apart: Vec<f32> = out.iter().zip(said).map(|(o, s)| o - s).collect();
        let apart = level(&apart) - level(said);
        println!("{engine:?}: understood {clear:.4}, {less:.2} dB less, apart {apart:.1} dB");
        assert!(clear > 0.98, "{engine:?}: {clear}");
        assert!(less.abs() < 1.0, "{engine:?}: {less}");
        // A sample off would be as much apart as it is loud.
        assert!(apart < -12.0, "{engine:?}: {apart}");
        let hops = said.as_chunks::<HOP>().0.iter().zip(&sure);
        let loud: Vec<f32> = hops
            .filter(|(hop, _)| level(*hop) > -30.0)
            .map(|(_, sure)| *sure)
            .collect();
        let knows = loud.iter().filter(|s| **s > 0.5).count() as f32 / loud.len() as f32;
        assert!(knows > 0.8, "{engine:?}: {knows}");
        assert!(sure.iter().all(|s| (0.0..=1.0).contains(s)));
    }
}

#[test]
fn a_noise_goes_and_is_no_voice() {
    let noise = hiss(7, 48_000 * 4, -40.0);
    for engine in MODELS {
        let (out, sure) = through(&mut *model(engine), &noise);
        let less = level(&noise) - level(&out[96_000..]);
        println!("{engine:?}: {less:.1} dB less");
        assert!(less > 20.0, "{engine:?}: {less}");
        assert!(sure[200..].iter().all(|s| *s < 0.5), "{engine:?}");
    }
}

/// Nothing comes for a while, then the voice again: it is as before.
#[test]
fn after_a_silence_the_voice_is_whole_again() {
    let said = voice();
    for engine in MODELS {
        let mut model = model(engine);
        let late = model.delay();
        let mut sound = said.clone();
        sound.resize(said.len().next_multiple_of(HOP) + 48_000, 0.0);
        let again = sound.len();
        sound.extend(&said);
        sound.resize(sound.len().next_multiple_of(HOP) + late, 0.0);
        let (out, _) = through(&mut *model, &sound);
        let quiet = &out[again - 24_000..again];
        assert!(level(quiet) < -90.0, "{engine:?}: {}", level(quiet));
        let second = &out[again + late..][..said.len()];
        let clear = understood(&said, second, 48_000.0);
        assert!(clear > 0.98, "{engine:?}: {clear}");
    }
}

/// Anything a broken driver may give: numbers come out, as far as numbers
/// go in ([`vanta_audio::chain`] sees to that).
#[test]
fn as_loud_as_it_may_be_it_stays_a_sound() {
    let loud = hiss(5, 48_000, 0.0)
        .iter()
        .map(|s| s * 8.0)
        .collect::<Vec<_>>();
    for engine in MODELS {
        let mut model = model(engine);
        let (out, _) = through(&mut *model, &loud);
        assert!(out.iter().all(|s| s.is_finite()), "{engine:?}");
        let (out, _) = through(&mut *model, &voice());
        assert!(out.iter().all(|s| s.is_finite()), "{engine:?}");
        assert!(level(&out) > -40.0, "{engine:?}: {}", level(&out));
    }
}

/// `06` M4, by hand and in a release build: how much of a hop's hundredth
/// of a second each takes, and how long it takes to be made.
#[test]
#[ignore = "a measurement"]
fn native_what_a_hop_costs() {
    use std::time::Instant;
    let sound: Vec<f32> = voice().into_iter().cycle().take(48_000 * 24).collect();
    for engine in MODELS {
        let began = Instant::now();
        let mut model = model(engine);
        let made = began.elapsed();
        let mut each: Vec<f64> = sound
            .as_chunks::<HOP>()
            .0
            .iter()
            .map(|hop| {
                let began = Instant::now();
                model.hop(hop, &mut [0.0; HOP]);
                began.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        let mean = each.iter().sum::<f64>() / each.len() as f64;
        each.sort_by(f64::total_cmp);
        println!(
            "{engine:?}: made in {:.0} ms; a hop {mean:.3} ms, 99 of 100 under {:.3}, most {:.3}",
            made.as_secs_f64() * 1000.0,
            each[each.len() * 99 / 100],
            each[each.len() - 1],
        );
    }
}
