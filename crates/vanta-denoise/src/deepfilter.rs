//! The neural engine: DeepFilterNet 3 (Schröter and others, 2023), worked
//! by `tract`.
//!
//! What is around its three nets follows the model's own runtime, libDF of
//! github.com/Rikorose/DeepFilterNet (MIT or Apache-2.0, `THIRD_PARTY.md`).
//! That one leaves out a net where the noise seems to need none; as each
//! net holds what it heard, one left out answers for the wrong hop from
//! then on (a voice lost 3 dB of itself). Here every net hears every hop.

use realfft::num_complex::Complex32;
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::internal::{format_err, ToDim};
use tract_pulse::model::{PulsedModel, PulsedModelExt};
use vanta_audio::aside::{Engine, HOP};

use crate::bands::{Heard, BANDS, FINE};
use crate::spectrum::{Spectrum, Transform, NOTHING, PARTS};

/// The nets as the model's authors publish them
/// (`DeepFilterNet3_onnx.tar.gz`, unpacked; `model/README.md`).
const LISTENS: &[u8] = include_bytes!("../model/enc.onnx");
const TURNS: &[u8] = include_bytes!("../model/erb_dec.onnx");
const FILTERS: &[u8] = include_bytes!("../model/df_dec.onnx");

/// The hops the nets hear before they answer for one.
const AHEAD: usize = 2;
/// The spectra a filtered part is made of: this many, `AHEAD` of them after
/// its own.
const ORDER: usize = 5;
/// The channels between the nets' layers.
const WIDE: usize = 64;

/// Speech over noise, decibels: with the first nobody speaks, with the
/// second somebody does.
const NOBODY: f32 = -10.0;
const SOMEBODY: f32 = 5.0;

/// A hop as quiet as this has no sound in it (its mean square), and after so
/// many of them nothing is left in the nets that would be heard.
const SILENT: f32 = 1e-7;
const EMPTY: u32 = 5;

/// How much of what is left between words goes, for a natural voice (the
/// post-filter of Valin and others, 2020).
const POLISH: f32 = 0.02;

type Net = TypedSimpleState<TypedModel, TypedSimplePlan<TypedModel>>;

/// A net that takes a hop at a time, `Dim::Hops` in its inputs' shapes.
fn net(bytes: &[u8], takes: &[(&str, &[Dim])], gives: Option<&[&str]>) -> TractResult<Net> {
    let mut net = tract_onnx::onnx()
        .with_ignore_output_shapes(true)
        .model_for_read(&mut &*bytes)?;
    let hops = net.symbols.sym("S");
    for (i, (_, shape)) in takes.iter().enumerate() {
        let shape = shape.iter().map(|d| match d {
            Dim::Hops => hops.to_dim(),
            Dim::Is(n) => n.to_dim(),
        });
        let shape: Vec<TDim> = shape.collect();
        net.set_input_fact(i, InferenceFact::dt_shape(f32::datum_type(), shape))?;
    }
    net = net.with_input_names(takes.iter().map(|(name, _)| name))?;
    if let Some(names) = gives {
        net = net.with_output_names(names)?;
    }
    net.analyse(true)?;
    let mut net = net.into_typed()?;
    net.declutter()?;
    let net = PulsedModel::new(&net, hops, &1.to_dim())?
        .into_typed()?
        .into_optimized()?;
    SimpleState::new(net.into_runnable()?)
}

#[derive(Clone, Copy)]
enum Dim {
    Hops,
    Is(usize),
}

pub struct DeepFilter {
    listens: Net,
    turns: Net,
    filters: Net,
    transform: Transform,
    heard: Heard,
    /// The last spectra, the newest at the end.
    noisy: [Spectrum; ORDER],
    natural: bool,
    /// The hops without a sound since the last one with some.
    silent: u32,
}

impl DeepFilter {
    pub fn new() -> TractResult<DeepFilter> {
        use Dim::{Hops, Is};
        let one = Is(1);
        let between = |parts: usize| [one, Is(WIDE), Hops, Is(parts)];
        let said = [one, Hops, Is(WIDE * BANDS / 4)];
        Ok(DeepFilter {
            listens: net(
                LISTENS,
                &[
                    ("feat_erb", &[one, one, Hops, Is(BANDS)]),
                    ("feat_spec", &[one, Is(2), Hops, Is(FINE)]),
                ],
                Some(&["e0", "e1", "e2", "e3", "emb", "c0", "lsnr"]),
            )?,
            turns: net(
                TURNS,
                &[
                    ("emb", &said),
                    ("e3", &between(BANDS / 4)),
                    ("e2", &between(BANDS / 4)),
                    ("e1", &between(BANDS / 2)),
                    ("e0", &between(BANDS)),
                ],
                None,
            )?,
            filters: net(
                FILTERS,
                &[("emb", &said), ("c0", &between(FINE))],
                Some(&["coefs"]),
            )?,
            transform: Transform::new(),
            heard: Heard::new(),
            noisy: [NOTHING; ORDER],
            natural: true,
            silent: 0,
        })
    }

    /// The clean spectrum of `AHEAD` hops ago, once `sound` came; how far
    /// the voice is over the noise, decibels.
    fn clean(&mut self, sound: &[f32; HOP], clean: &mut Spectrum) -> TractResult<f32> {
        self.noisy.rotate_left(1);
        self.transform.of(sound, &mut self.noisy[ORDER - 1])?;
        let new = &self.noisy[ORDER - 1];
        let mut bands = Tensor::zero::<f32>(&[1, 1, 1, BANDS])?;
        self.heard.bands(new, bands.as_slice_mut::<f32>()?);
        let mut fine = Tensor::zero::<f32>(&[1, 2, 1, FINE])?;
        self.heard.fine(new, fine.as_slice_mut::<f32>()?);

        let listened = self.listens.run(tvec!(bands.into(), fine.into()))?;
        let Ok([e0, e1, e2, e3, said, c0, over]) = <[TValue; 7]>::try_from(listened.into_vec())
        else {
            return Err(format_err!("the first net has other outputs"));
        };
        let over = over.as_slice::<f32>()?.first().copied().unwrap_or(0.0);
        let gains = self.turns.run(tvec!(said.clone(), e3, e2, e1, e0))?;
        let filter = self.filters.run(tvec!(said, c0))?;
        let (gains, filter) = (gains[0].as_slice::<f32>()?, filter[0].as_slice::<f32>()?);
        if gains.len() != BANDS || filter.len() != FINE * ORDER * 2 {
            return Err(format_err!("the nets' answers have another shape"));
        }

        let raw = &self.noisy[ORDER - 1 - AHEAD];
        *clean = *raw;
        self.heard.turn(clean, gains);
        // The voice's own place is not turned down but put together again,
        // of itself and what is around it in time.
        let parts = filter.as_chunks::<2>().0.as_chunks::<ORDER>().0;
        for (at, (out, much)) in clean.iter_mut().zip(parts).enumerate() {
            let from = self.noisy.iter().map(|s| s[at]);
            *out = from
                .zip(much)
                .map(|(s, [re, im])| s * Complex32::new(*re, *im))
                .sum();
        }
        if self.natural {
            polish(raw, clean);
        }
        Ok(over)
    }
}

/// What is mostly noise goes a little further down, what is mostly voice a
/// little up.
fn polish(raw: &Spectrum, clean: &mut Spectrum) {
    const LEAST: f32 = 1e-12;
    for (raw, clean) in raw.iter().zip(&mut clean[..PARTS - 1]) {
        let much = (clean.norm() / (raw.norm() + LEAST)).clamp(LEAST, 1.0);
        let sin = (much * std::f32::consts::FRAC_PI_2).sin();
        *clean *= (1.0 + POLISH) / (1.0 + POLISH / (sin * sin));
    }
}

impl Engine for DeepFilter {
    fn delay(&self) -> usize {
        // A window is whole a hop later, and the nets hear on.
        HOP * (1 + AHEAD)
    }

    fn natural(&mut self, on: bool) {
        self.natural = on;
    }

    fn hop(&mut self, sound: &[f32; HOP], clean: &mut [f32; HOP]) -> f32 {
        let loud = sound.iter().map(|s| s * s).sum::<f32>() / HOP as f32;
        self.silent = if loud < SILENT { self.silent + 1 } else { 0 };
        if self.silent > EMPTY {
            clean.fill(0.0);
            return 0.0;
        }
        let mut spectrum = NOTHING;
        let done = self.clean(sound, &mut spectrum).and_then(|over| {
            self.transform.sound(&mut spectrum, clean)?;
            Ok(over)
        });
        match done {
            Ok(over) => ((over - NOBODY) / (SOMEBODY - NOBODY)).clamp(0.0, 1.0),
            Err(_) => {
                // Nothing in the nets can fail once they answered; should
                // one ever, the voice goes on as it came.
                *clean = *sound;
                0.0
            }
        }
    }
}
