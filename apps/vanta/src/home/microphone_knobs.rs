//! What there is to turn for the microphone's sound (`06` M3, M5): every
//! stage in its order, with its switches, sliders and choices. The cards
//! and the studio make their rows from this.

use std::rc::Rc;

use vanta_audio::eq::{Band, Preset};
use vanta_audio::settings::{Engine, Settings};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind as Node, NodeId, Props, Size, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingRow, Trailing};
use vanta_ui::widgets::label::Value;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Range, Widget};
use windows::core::Result;

use super::microphone_sound::{change, change_by, is_by};
use crate::i18n::{is_arabic, tr, trf};
use crate::microphone::simple;
use crate::microphone::sound::Kept;

/// What is done to the sound, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Input,
    Rumble,
    Hum,
    Noise,
    Clicks,
    Gate,
    Hiss,
    Equaliser,
    Even,
    Air,
    Output,
}

impl Stage {
    pub const ALL: [Stage; 11] = [
        Stage::Input,
        Stage::Rumble,
        Stage::Hum,
        Stage::Noise,
        Stage::Clicks,
        Stage::Gate,
        Stage::Hiss,
        Stage::Equaliser,
        Stage::Even,
        Stage::Air,
        Stage::Output,
    ];

    /// Its name (English), and what it does.
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Stage::Input => ("Input", "How loud the microphone comes in."),
            Stage::Rumble => (
                "Rumble",
                "Takes out what lies under a voice: steps, a knock on the desk.",
            ),
            Stage::Hum => (
                "Hum",
                "Takes out the hum of the mains, 50 or 60 Hz, and what rings with it.",
            ),
            Stage::Noise => (
                "Noise",
                "Takes out fans, the room and what goes on behind you now and then.",
            ),
            Stage::Clicks => ("Keys", "Turns keyboard and mouse clicks down."),
            Stage::Gate => ("Gate", "Closes the microphone while nobody speaks."),
            Stage::Hiss => ("S sounds", "Softens sharp S and SH sounds."),
            Stage::Equaliser => (
                "Tone",
                "Makes low, middle and high parts louder or quieter.",
            ),
            Stage::Even => ("Levelling", "Brings loud and quiet words closer together."),
            Stage::Air => ("Air", "Adds a little brightness to the top of the voice."),
            Stage::Output => (
                "Output",
                "How loud apps hear you. The limiter keeps every peak under its ceiling.",
            ),
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Stage::Input => Icon::Mic,
            Stage::Rumble => Icon::AudioWaveform,
            Stage::Hum => Icon::Zap,
            Stage::Noise => Icon::Wind,
            Stage::Clicks => Icon::Keyboard,
            Stage::Gate => Icon::DoorOpen,
            Stage::Hiss => Icon::Speech,
            Stage::Equaliser => Icon::SlidersVertical,
            Stage::Even => Icon::AudioLines,
            Stage::Air => Icon::Sparkles,
            Stage::Output => Icon::ArrowUpToLine,
        }
    }

    /// Whether it does something to the sound now.
    pub fn works(self, s: &Settings) -> bool {
        match self {
            Stage::Input => s.trim != 0.0,
            Stage::Rumble => s.cut.on,
            Stage::Hum => s.hum,
            Stage::Noise => s.engine != Engine::Off,
            Stage::Clicks => s.clicks > 0.0,
            Stage::Gate => s.gate.on,
            Stage::Hiss => s.soft.on,
            Stage::Equaliser => s.eq,
            Stage::Even => s.compressor.on,
            Stage::Air => s.air > 0.0,
            // The limiter always does.
            Stage::Output => true,
        }
    }

    /// Whether it has a switch of its own, and turning it.
    pub fn turn(self, k: &mut Kept, on: bool) {
        let s = &mut k.sound;
        match self {
            Stage::Input | Stage::Output => {}
            Stage::Rumble => s.cut.on = on,
            Stage::Hum => s.hum = on,
            Stage::Noise if !on => s.engine = Engine::Off,
            Stage::Noise if s.engine == Engine::Off => s.engine = Settings::default().engine,
            Stage::Noise => {}
            Stage::Clicks => s.clicks = if on { 0.5 } else { 0.0 },
            Stage::Gate => s.gate.on = on,
            Stage::Hiss => s.soft.on = on,
            // On with nothing drawn it would change nothing.
            Stage::Equaliser if on && !s.bands.iter().any(Band::works) => {
                let preset = k.preset.filter(|p| *p != Preset::Flat);
                simple::take(k, preset.unwrap_or(Preset::Clarity));
            }
            Stage::Equaliser => s.eq = on,
            Stage::Even => s.compressor.on = on,
            Stage::Air => s.air = if on { 0.2 } else { 0.0 },
        }
    }

    pub fn has_switch(self) -> bool {
        !matches!(self, Stage::Input | Stage::Output)
    }

    pub fn knobs(self) -> &'static [Knob] {
        match self {
            Stage::Input => INPUT,
            Stage::Rumble => RUMBLE,
            Stage::Hum => &[],
            Stage::Noise => NOISE,
            Stage::Clicks => CLICKS,
            Stage::Gate => GATE,
            Stage::Hiss => HISS,
            Stage::Equaliser => TONE,
            Stage::Even => EVEN,
            Stage::Air => AIR,
            Stage::Output => OUTPUT,
        }
    }
}

type Get<T> = fn(&Kept) -> T;
type Set<T> = fn(&mut Kept, T);

pub enum Kind {
    Switch(Get<bool>, Set<bool>),
    Slide {
        /// The least, the most, a step, and what it comes with.
        range: [f64; 4],
        get: Get<f64>,
        set: Set<f64>,
        words: fn(f64) -> String,
    },
    /// The last: what it says when it is none of them.
    Pick(
        &'static [&'static str],
        Get<Option<usize>>,
        Set<usize>,
        &'static str,
    ),
}

/// One thing to turn.
pub struct Knob {
    /// English, as the page says it.
    pub name: &'static str,
    pub says: &'static str,
    pub kind: Kind,
    /// Whether it does anything as the others are now.
    pub counts: Get<bool>,
}

impl Knob {
    /// What it does, as the others are now.
    fn says_now(&self, k: &Kept) -> &'static str {
        if self.name == OPENS_AT && k.sound.gate.smart && noisy(k) {
            "“Opens for a voice” is on: speech opens it at any level. This one counts only while VANTA isn't sure that somebody speaks."
        } else {
            self.says
        }
    }
}

fn always(_: &Kept) -> bool {
    true
}

/// The sign stays before its figures in an Arabic line.
fn signed(sign: char, figures: &str) -> String {
    let mark = if is_arabic() { "\u{200E}" } else { "" };
    format!("{mark}{sign}{figures}")
}

pub fn number(v: f64, digits: usize) -> String {
    let text = format!("{:+.*}", digits, v);
    // The sign is a minus, not a hyphen.
    match text.strip_prefix('-') {
        Some(rest) if rest.trim_start_matches(['0', '.']).is_empty() => rest.to_owned(),
        Some(rest) => signed('−', rest),
        None => text.trim_start_matches('+').to_owned(),
    }
}

pub fn decibels(v: f64) -> String {
    let digits = usize::from(v.fract() != 0.0);
    trf("{} dB", &[&number(v, digits)])
}

/// With its sign, as what is added.
pub fn gained(v: f64) -> String {
    let digits = usize::from(v.fract() != 0.0);
    let figures = number(v, digits);
    let figures = match v > 0.0 {
        true => signed('+', &figures),
        false => figures,
    };
    trf("{} dB", &[&figures])
}

pub fn percent(v: f64) -> String {
    trf("{}%", &[&format!("{v:.0}")])
}

pub fn hertz(v: f64) -> String {
    trf("{} Hz", &[&format!("{v:.0}")])
}

fn millis(v: f64) -> String {
    let digits = usize::from(v < 10.0 && v.fract() != 0.0);
    trf("{} ms", &[&format!("{v:.digits$}")])
}

/// A slider whose steps are the same ratio, not the same number: from
/// `least` to `most` over 0 to 100.
pub fn along(v: f64, least: f64, most: f64) -> f64 {
    least * (most / least).powf(v / 100.0)
}

pub fn place(value: f64, least: f64, most: f64) -> f64 {
    (value.max(least) / least).ln() / (most / least).ln() * 100.0
}

/// Two figures that count are enough.
pub fn rounded(v: f64) -> f64 {
    match v {
        v if v < 10.0 => (v * 10.0).round() / 10.0,
        v if v < 100.0 => v.round(),
        v => (v / 10.0).round() * 10.0,
    }
}

const ATTACK: (f64, f64) = (0.1, 100.0);
const RELEASE: (f64, f64) = (10.0, 1000.0);

static INPUT: &[Knob] = &[Knob {
    name: "Microphone boost",
    says: "Before everything else. The peaks of your voice belong near −12 dB.",
    kind: Kind::Slide {
        range: [-24.0, 24.0, 0.5, 0.0],
        get: |k| k.sound.trim.into(),
        set: |k, v| k.sound.trim = v as f32,
        words: gained,
    },
    counts: always,
}];

static RUMBLE: &[Knob] = &[
    Knob {
        name: "Takes out below",
        says: "A deep voice begins near 90 Hz.",
        kind: Kind::Slide {
            range: [40.0, 200.0, 5.0, 80.0],
            get: |k| k.sound.cut.hz.into(),
            set: |k, v| k.sound.cut.hz = v as f32,
            words: hertz,
        },
        counts: |k| k.sound.cut.on,
    },
    Knob {
        name: "Steeper",
        says: "24 dB less for each octave under it, not 12.",
        kind: Kind::Switch(|k| k.sound.cut.steep, |k, on| k.sound.cut.steep = on),
        counts: |k| k.sound.cut.on,
    },
];

fn noisy(k: &Kept) -> bool {
    k.sound.engine != Engine::Off
}

static NOISE: &[Knob] = &[
    Knob {
        name: "Noise engine",
        says:
            "Neural hears a voice best. Lightweight is for slow PCs, Classic has the least delay.",
        kind: Kind::Pick(
            &["Neural", "Lightweight", "Classic"],
            |k| match k.sound.engine {
                Engine::Neural => Some(0),
                Engine::Light => Some(1),
                Engine::Classic => Some(2),
                Engine::Off => None,
            },
            |k, i| k.sound.engine = [Engine::Neural, Engine::Light, Engine::Classic][i.min(2)],
            "Off",
        ),
        counts: always,
    },
    Knob {
        name: "How much noise goes",
        says: "More of it takes more of the room, and a little of the voice.",
        kind: Kind::Slide {
            range: [0.0, 100.0, 1.0, 60.0],
            get: |k| (k.sound.strength * 100.0).round().into(),
            set: |k, v| k.sound.strength = v as f32 / 100.0,
            words: percent,
        },
        counts: noisy,
    },
    Knob {
        name: "Keep it natural",
        says: "A little of the room stays, so that words keep their edges.",
        kind: Kind::Switch(|k| k.sound.natural, |k, on| k.sound.natural = on),
        counts: noisy,
    },
];

static CLICKS: &[Knob] = &[Knob {
    name: "Against clicks",
    says: "Quick, sharp sounds go down by up to 18 dB; words are left alone.",
    kind: Kind::Slide {
        range: [0.0, 100.0, 1.0, 50.0],
        get: |k| (k.sound.clicks * 100.0).round().into(),
        set: |k, v| k.sound.clicks = v as f32 / 100.0,
        words: percent,
    },
    counts: always,
}];

/// What the gate does with each decibel under its level.
const RATIOS: [Option<f32>; 5] = [Some(1.5), Some(2.0), Some(3.0), Some(4.0), None];

fn gate(k: &Kept) -> bool {
    k.sound.gate.on
}

const OPENS_AT: &str = "Opens at";

static GATE: &[Knob] = &[
    Knob {
        name: OPENS_AT,
        says: "Over the room's noise, under your quietest word.",
        kind: Kind::Slide {
            range: [-80.0, 0.0, 1.0, -45.0],
            get: |k| k.sound.gate.threshold.into(),
            set: |k, v| k.sound.gate.threshold = v as f32,
            words: decibels,
        },
        counts: gate,
    },
    Knob {
        name: "Closes",
        says: "A soft gate lets some of the room by; a hard one is silent.",
        kind: Kind::Pick(
            &["Very softly", "Softly", "Firmly", "Hard", "All the way"],
            |k| {
                let far = |r: &Option<f32>| {
                    let (a, b) = (r.unwrap_or(9.0), k.sound.gate.ratio.unwrap_or(9.0));
                    ((a - b).abs() * 100.0) as u32
                };
                (0..RATIOS.len()).min_by_key(|i| far(&RATIOS[*i]))
            },
            |k, i| k.sound.gate.ratio = RATIOS[i.min(RATIOS.len() - 1)],
            "Custom",
        ),
        counts: gate,
    },
    Knob {
        name: "Opens for a voice",
        says: "Even a quiet one: the beginning of a word is never cut off.",
        kind: Kind::Switch(|k| k.sound.gate.smart, |k, on| k.sound.gate.smart = on),
        counts: |k| gate(k) && noisy(k),
    },
    Knob {
        name: "Opens within",
        says: "It hears each word 5 ms before it lets it by.",
        kind: Kind::Slide {
            range: [1.0, 50.0, 1.0, 3.0],
            get: |k| k.sound.gate.attack.into(),
            set: |k, v| k.sound.gate.attack = v as f32,
            words: millis,
        },
        counts: gate,
    },
    Knob {
        name: "Stays open for",
        says: "Over the short pauses inside a sentence.",
        kind: Kind::Slide {
            range: [0.0, 500.0, 10.0, 150.0],
            get: |k| k.sound.gate.hold.into(),
            set: |k, v| k.sound.gate.hold = v as f32,
            words: millis,
        },
        counts: gate,
    },
    Knob {
        name: "Closes within",
        says: "Longer keeps the end of a word.",
        kind: Kind::Slide {
            range: [20.0, 1000.0, 10.0, 180.0],
            get: |k| k.sound.gate.release.into(),
            set: |k, v| k.sound.gate.release = v as f32,
            words: millis,
        },
        counts: gate,
    },
];

static HISS: &[Knob] = &[
    Knob {
        name: "S sounds from",
        says: "Louder ones than this are turned down.",
        kind: Kind::Slide {
            range: [-60.0, 0.0, 1.0, -32.0],
            get: |k| k.sound.soft.threshold.into(),
            set: |k, v| k.sound.soft.threshold = v as f32,
            words: decibels,
        },
        counts: |k| k.sound.soft.on,
    },
    Knob {
        name: "Down by at most",
        says: "Too much of it lisps.",
        kind: Kind::Slide {
            range: [0.0, 12.0, 0.5, 6.0],
            get: |k| k.sound.soft.range.into(),
            set: |k, v| k.sound.soft.range = v as f32,
            words: decibels,
        },
        counts: |k| k.sound.soft.on,
    },
];

/// The names of [`Preset::ALL`].
pub const PRESETS: [&str; 8] = [
    "Flat",
    "Warm voice",
    "Broadcast",
    "Clear voice",
    "Less boxy",
    "Podcast",
    "Headset fix",
    "Thin microphone",
];

static TONE: &[Knob] = &[Knob {
    name: "Shape of the voice",
    says: "Where the curve begins. Move its points to make it your own.",
    kind: Kind::Pick(
        &PRESETS,
        |k| {
            let shaped = k.sound.bands.iter().any(|b| b.on);
            let preset = if shaped { k.preset } else { Some(Preset::Flat) };
            preset.and_then(|p| Preset::ALL.iter().position(|q| *q == p))
        },
        |k, i| simple::take(k, Preset::ALL[i.min(Preset::ALL.len() - 1)]),
        "Custom",
    ),
    counts: always,
}];

fn even(k: &Kept) -> bool {
    k.sound.compressor.on
}

static EVEN: &[Knob] = &[
    Knob {
        name: "Levels what is over",
        says: "Lower reaches quieter words too.",
        kind: Kind::Slide {
            range: [-60.0, 0.0, 1.0, -24.0],
            get: |k| k.sound.compressor.threshold.into(),
            set: |k, v| k.sound.compressor.threshold = v as f32,
            words: decibels,
        },
        counts: even,
    },
    Knob {
        name: "Ratio",
        says: "So many decibels more come out as one.",
        kind: Kind::Slide {
            range: [1.5, 10.0, 0.5, 3.0],
            get: |k| k.sound.compressor.ratio.into(),
            set: |k, v| k.sound.compressor.ratio = v as f32,
            words: |v| format!("{v:.1} : 1"),
        },
        counts: even,
    },
    Knob {
        name: "Soft knee",
        says: "How gently it begins.",
        kind: Kind::Slide {
            range: [0.0, 24.0, 1.0, 9.0],
            get: |k| k.sound.compressor.knee.into(),
            set: |k, v| k.sound.compressor.knee = v as f32,
            words: decibels,
        },
        counts: even,
    },
    Knob {
        name: "Turns down within",
        says: "Longer lets the first sound of a word through.",
        kind: Kind::Slide {
            range: [0.0, 100.0, 1.0, 63.4],
            get: |k| place(k.sound.compressor.attack.into(), ATTACK.0, ATTACK.1).round(),
            set: |k, v| k.sound.compressor.attack = rounded(along(v, ATTACK.0, ATTACK.1)) as f32,
            words: |v| millis(rounded(along(v, ATTACK.0, ATTACK.1))),
        },
        counts: even,
    },
    Knob {
        name: "Comes back by itself",
        says: "Quickly after a single peak, slowly after a long sentence.",
        kind: Kind::Switch(
            |k| k.sound.compressor.auto_release,
            |k, on| k.sound.compressor.auto_release = on,
        ),
        counts: even,
    },
    Knob {
        name: "Comes back within",
        says: "Too short is heard as pumping.",
        kind: Kind::Slide {
            range: [0.0, 100.0, 1.0, 60.0],
            get: |k| place(k.sound.compressor.release.into(), RELEASE.0, RELEASE.1).round(),
            set: |k, v| {
                k.sound.compressor.release = rounded(along(v, RELEASE.0, RELEASE.1)) as f32;
            },
            words: |v| millis(rounded(along(v, RELEASE.0, RELEASE.1))),
        },
        counts: |k| even(k) && !k.sound.compressor.auto_release,
    },
    Knob {
        name: "Makes up the loss",
        says: "Everything is a little louder, by what the loud words lost.",
        kind: Kind::Switch(
            |k| k.sound.compressor.auto_make_up,
            |k, on| k.sound.compressor.auto_make_up = on,
        ),
        counts: even,
    },
    Knob {
        name: "Louder by",
        says: "Added after the levelling.",
        kind: Kind::Slide {
            range: [0.0, 24.0, 0.5, 0.0],
            get: |k| k.sound.compressor.make_up.into(),
            set: |k, v| k.sound.compressor.make_up = v as f32,
            words: gained,
        },
        counts: |k| even(k) && !k.sound.compressor.auto_make_up,
    },
    Knob {
        name: "Follows",
        says: "Loudness, as the ear does, or every single peak.",
        kind: Kind::Pick(
            &["Loudness", "Peaks"],
            |k| Some(usize::from(!k.sound.compressor.rms)),
            |k, i| k.sound.compressor.rms = i == 0,
            "Custom",
        ),
        counts: even,
    },
    Knob {
        name: "Doesn't count below",
        says: "A deep voice alone would hold everything down.",
        kind: Kind::Slide {
            range: [20.0, 300.0, 10.0, 90.0],
            get: |k| k.sound.compressor.side_cut.into(),
            set: |k, v| k.sound.compressor.side_cut = v as f32,
            words: hertz,
        },
        counts: even,
    },
    Knob {
        name: "Levelled part",
        says: "The rest of the sound stays as it was.",
        kind: Kind::Slide {
            range: [0.0, 100.0, 1.0, 100.0],
            get: |k| (k.sound.compressor.mix * 100.0).round().into(),
            set: |k, v| k.sound.compressor.mix = v as f32 / 100.0,
            words: percent,
        },
        counts: even,
    },
];

static AIR: &[Knob] = &[Knob {
    name: "How much air",
    says: "Overtones of the voice itself, over 5 kHz.",
    kind: Kind::Slide {
        range: [0.0, 100.0, 1.0, 20.0],
        get: |k| (k.sound.air * 100.0).round().into(),
        set: |k, v| k.sound.air = v as f32 / 100.0,
        words: percent,
    },
    counts: always,
}];

static OUTPUT: &[Knob] = &[
    Knob {
        name: "Louder or quieter",
        says: "What apps hear, after everything else.",
        kind: Kind::Slide {
            range: [-24.0, 24.0, 0.5, 0.0],
            get: |k| k.sound.output.into(),
            set: |k, v| k.sound.output = v as f32,
            words: gained,
        },
        counts: always,
    },
    Knob {
        name: "Never louder than",
        says: "The limiter: no peak gets over it, whatever you do.",
        kind: Kind::Slide {
            range: [-12.0, 0.0, 0.5, -1.0],
            get: |k| k.sound.ceiling.into(),
            set: |k, v| k.sound.ceiling = v as f32,
            words: decibels,
        },
        counts: always,
    },
];

/// A knob on the page.
#[derive(Clone)]
enum Control {
    Switch(Toggle),
    Slide(Slider, Value),
    Pick(Select),
}

/// A slider's width, and its figure's beside it.
pub const SLIDER: f32 = 200.0;
pub const FIGURE: f32 = 96.0;

/// `slider` with what it stands at beside it.
pub(super) fn figured(b: &mut Builder, slider: &Slider) -> (NodeId, Value) {
    let cx = Rc::clone(b.cx());
    let figure = Value::new(&cx, b.tree(), "", Style::BODY.number(), TEXT_SECONDARY)
        .at_end()
        .unread();
    let fixed = b.tree().props(figure.node());
    let wide = Size::new(FIGURE, fixed.min.h);
    b.tree().set_props(
        figure.node(),
        Props {
            min: wide,
            max: Size::new(FIGURE, f32::INFINITY),
            ..fixed
        },
    );
    let line = b.tree().add(
        Node::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(line, slider.node());
    b.tree().append(line, figure.node());
    b.live(slider.clone());
    b.still(figure.clone());
    (line, figure)
}

/// A knob's row.
#[derive(Clone)]
pub struct Made {
    knob: &'static Knob,
    pub row: SettingRow,
    control: Control,
}

impl Made {
    /// The row for `knob`, showing what `kept` has.
    pub(super) fn new(b: &mut Builder, knob: &'static Knob, kept: &Kept) -> Result<Made> {
        let cx = Rc::clone(b.cx());
        let name = tr(knob.name);
        let (control, trailing) = match &knob.kind {
            Kind::Switch(_, set) => {
                let toggle = Toggle::new(&cx, b.tree(), "")?;
                let set = *set;
                toggle.on_change(move |on| change(|k| set(k, on)));
                (Control::Switch(toggle.clone()), Trailing::Toggle(toggle))
            }
            Kind::Slide {
                range: [min, max, step, comes],
                set,
                words,
                ..
            } => {
                let range = Range {
                    min: *min,
                    max: *max,
                    value: *comes,
                    step: *step,
                };
                let slider = Slider::new(&cx, b.tree(), name, range)?
                    .width(b.tree(), SLIDER)
                    .default_value(*comes)
                    .format(*words);
                let set = *set;
                slider.on_change(move |v| change_by(knob.name, |k| set(k, v)));
                let (node, figure) = figured(b, &slider);
                (Control::Slide(slider, figure), Trailing::Control(node))
            }
            Kind::Pick(names, _, set, none) => {
                let layer = b.layer().clone();
                let names = names.map_names();
                let select = Select::new(&cx, &layer, b.tree(), name, &names, None)?;
                select.set_placeholder(tr(none))?;
                let set = *set;
                select.on_change(move |i| change(|k| set(k, i)));
                let node = select.node();
                b.live(select.clone());
                (Control::Pick(select), Trailing::Control(node))
            }
        };
        let row = SettingRow::new(&cx, b.tree(), None, name, Some(tr(knob.says)), trailing)?
            .wrap(b.tree());
        let made = Made { knob, row, control };
        made.show(kept)?;
        Ok(made)
    }

    /// Whether it has a place on the page now.
    pub fn counts(&self, kept: &Kept) -> bool {
        (self.knob.counts)(kept)
    }

    /// Its slider was the last thing turned: it is not taken from under the
    /// hand, though its end may be what turns its stage off.
    pub(super) fn is_held(&self) -> bool {
        is_by(self.knob.name)
    }

    pub fn show(&self, kept: &Kept) -> Result<()> {
        let says = tr(self.knob.says_now(kept));
        self.row.set_text(tr(self.knob.name), Some(says))?;
        match (&self.control, &self.knob.kind) {
            (Control::Switch(toggle), Kind::Switch(get, _)) => toggle.set_on(get(kept)),
            (Control::Slide(slider, figure), Kind::Slide { get, words, .. }) => {
                let v = get(kept);
                figure.set_text(&words(v))?;
                // One that is held is where the hand has it.
                if slider.dragged() {
                    return Ok(());
                }
                slider.set_value(v)
            }
            (Control::Pick(select), Kind::Pick(_, get, ..)) => select.set_chosen(get(kept)),
            _ => Ok(()),
        }
    }
}

trait Names {
    fn map_names(&self) -> Vec<String>;
}

impl Names for &[&'static str] {
    fn map_names(&self) -> Vec<String> {
        self.iter().map(|n| tr(n).to_owned()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_audio::dynamics::{Compressor, Gate};
    use vanta_audio::settings::Profile;

    #[test]
    fn every_knob_reads_what_it_wrote_and_comes_as_the_settings_do() {
        let comes = Kept::from(Profile::Chat);
        for stage in Stage::ALL {
            for knob in stage.knobs() {
                let name = knob.name;
                match &knob.kind {
                    Kind::Switch(get, set) => {
                        for on in [true, false] {
                            let mut k = comes;
                            k.change(|k| set(k, on));
                            assert_eq!(get(&k), on, "{name}");
                        }
                    }
                    Kind::Slide {
                        range: [min, max, step, first],
                        get,
                        set,
                        ..
                    } => {
                        assert!((min..=max).contains(&first), "{name}");
                        for v in [
                            *min,
                            *max,
                            (min + step * ((max - min) / step / 2.0).round()),
                        ] {
                            let mut k = comes;
                            k.change(|k| set(k, v));
                            assert!((get(&k) - v).abs() <= step / 2.0, "{name}: {v}");
                        }
                    }
                    Kind::Pick(names, get, set, _) => {
                        for i in 0..names.len() {
                            let mut k = comes;
                            k.change(|k| set(k, i));
                            assert_eq!(get(&k), Some(i), "{name}");
                        }
                    }
                }
            }
        }
        let gate = Gate::default();
        assert!(gate.on && Compressor::default().on);
    }

    #[test]
    fn a_stages_switch_turns_it() {
        for stage in Stage::ALL.into_iter().filter(|s| s.has_switch()) {
            let mut k = Kept::from(Profile::Chat);
            for on in [true, false, true] {
                k.change(|k| stage.turn(k, on));
                assert_eq!(stage.works(&k.sound), on, "{stage:?}");
            }
        }
    }

    /// "Tone" turned on with nothing drawn was on and changed nothing.
    #[test]
    fn tone_turned_on_is_heard() {
        let heard = |k: &Kept| k.sound.eq && k.sound.bands.iter().any(Band::works);
        let mut k = Kept::from(Profile::Chat);
        k.change(|k| Stage::Equaliser.turn(k, true));
        assert!(heard(&k));
        assert_eq!(k.preset, Some(Preset::Clarity));
        // The slider at nothing leaves the bands on, at 0 dB.
        k.change(|k| simple::take(k, Preset::Podcast));
        k.change(|k| simple::Slide::Clarity.set(k, 0.0));
        assert!(!heard(&k));
        k.change(|k| Stage::Equaliser.turn(k, true));
        assert!(heard(&k));
        assert_eq!(k.preset, Some(Preset::Podcast));
        // What was drawn by hand is what comes back.
        k.change(|k| simple::draw(k, 2, 3000.0, 6.0));
        let drawn = k;
        k.change(|k| Stage::Equaliser.turn(k, false));
        k.change(|k| Stage::Equaliser.turn(k, true));
        assert_eq!(k, drawn);
    }

    /// It said "Custom" of an engine that is off.
    #[test]
    fn without_an_engine_the_choice_says_off() {
        let mut k = Kept::from(Profile::Chat);
        k.change(|k| Stage::Noise.turn(k, false));
        let Kind::Pick(_, get, _, none) = &NOISE[0].kind else {
            panic!("the engine is a choice");
        };
        assert_eq!((get(&k), *none), (None, "Off"));
    }

    #[test]
    fn the_gates_level_is_told_as_it_counts() {
        let opens = &GATE[0];
        let mut k = Kept::from(Profile::Chat);
        assert_ne!(opens.says_now(&k), opens.says, "a voice opens it anyhow");
        k.change(|k| k.sound.gate.smart = false);
        assert_eq!(opens.says_now(&k), opens.says);
        // Nobody knows a voice without the noise engine.
        k.change(|k| {
            k.sound.gate.smart = true;
            k.sound.engine = Engine::Off;
        });
        assert_eq!(opens.says_now(&k), opens.says);
    }

    #[test]
    fn numbers_are_written_with_a_minus() {
        assert_eq!(number(-12.0, 0), "−12");
        assert_eq!(number(-0.0, 0), "0");
        assert_eq!(number(3.5, 1), "3.5");
    }
}
