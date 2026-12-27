//! The equaliser's editor (`06` M5): its curve over the sound it works on,
//! as wide as the page, and under it the band that is chosen, to set by
//! name and number.

use std::cell::Cell;
use std::rc::Rc;

use vanta_audio::biquad::Shape;
use vanta_audio::eq::{curve, Band, BANDS, MOST};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::curve::{CurveEditor, Lines, Point};
use vanta_ui::widgets::frame::{SettingRow, Trailing};
use vanta_ui::widgets::label::Value;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Handler, Range, Widget};
use windows::core::Result;

use super::microphone_knobs::{along, figured, gained, hertz, place, rounded, SLIDER};
use super::microphone_meters::{Hears, Now};
use super::microphone_sound::{change, kept, log, Shows};
use crate::i18n::{tr, trf};
use crate::microphone::simple;
use crate::microphone::sound::Kept;

/// The curve is worked out at this rate: the one nearly every microphone
/// has.
const RATE: f32 = 48_000.0;
/// Its points, from 20 Hz to 20 kHz.
const POINTS: usize = 160;
const LOW: f64 = 20.0;
const HIGH: f64 = 20_000.0;
const HIGH_DIP: f32 = 260.0;
/// The quietest and the loudest of the spectrum shown, decibels.
const FLOOR: f32 = -96.0;
const TOP: f32 = -12.0;
/// How wide a band may be, from the narrowest: Q.
const WIDE: (f64, f64) = (0.3, 12.0);

const SHAPES: [(Shape, &str); 6] = [
    (Shape::Bell, "Bell"),
    (Shape::LowShelf, "Low shelf"),
    (Shape::HighShelf, "High shelf"),
    (Shape::HighPass, "High pass"),
    (Shape::LowPass, "Low pass"),
    (Shape::Notch, "Narrow cut"),
];

/// Whether a shape has a gain.
fn lifts(shape: Shape) -> bool {
    matches!(shape, Shape::Bell | Shape::LowShelf | Shape::HighShelf)
}

/// Where a gain is on the plot, from its bottom.
fn up(db: f32) -> f32 {
    (db + MOST) / (2.0 * MOST)
}

fn across(hz: f64) -> f32 {
    (place(hz, LOW, HIGH) / 100.0) as f32
}

fn hz_at(x: f32) -> f64 {
    rounded(along(f64::from(x) * 100.0, LOW, HIGH))
}

/// The points of the editor for `k`'s bands.
fn points(k: &Kept) -> Vec<Point> {
    let point = |b: &Band| Point {
        x: across(b.hz.into()),
        y: if lifts(b.shape) { up(b.db) } else { 0.5 },
        on: b.on && k.sound.eq,
        lifts: lifts(b.shape),
    };
    k.sound.bands.iter().map(point).collect()
}

fn heights(k: &Kept) -> Vec<f32> {
    let hz = |i: usize| along(i as f64 / (POINTS - 1) as f64 * 100.0, LOW, HIGH) as f32;
    let at = |i| match k.sound.eq {
        true => up(curve(&k.sound.bands, RATE, hz(i))),
        false => 0.5,
    };
    (0..POINTS).map(at).collect()
}

/// "Band 3: 3,200 Hz, +2 dB".
fn said(k: &Kept, band: usize) -> String {
    let Some(b) = k.sound.bands.get(band) else {
        return String::new();
    };
    let (n, hz) = (band + 1, hertz(b.hz.into()));
    if !b.on {
        return trf("Band {}: off", &[&n]);
    }
    if lifts(b.shape) {
        trf("Band {}: {}, {}", &[&n, &hz, &gained(half(b.db))])
    } else {
        trf("Band {}: {}", &[&n, &hz])
    }
}

/// On the half decibels.
fn half(db: f32) -> f64 {
    f64::from((db * 2.0).round() / 2.0)
}

/// The editor, and the rows of the chosen band.
pub(super) struct Equaliser {
    pub editor: CurveEditor,
    pub rows: Vec<SettingRow>,
    bands: Segmented,
    band: Rc<Cell<usize>>,
    on: Toggle,
    shape: Select,
    hz: (Slider, Value),
    db: (Slider, Value),
    wide: (Slider, Value),
    picked: Handler<()>,
}

/// The user changes the chosen band.
fn set(band: &Cell<usize>, f: impl FnOnce(&mut Band)) {
    let i = band.get();
    change(|k| {
        k.preset = None;
        k.sound.eq = true;
        if let Some(b) = k.sound.bands.get_mut(i) {
            f(b);
        }
    });
}

impl Equaliser {
    /// The editor and the rows.
    pub fn new(b: &mut Builder) -> Result<Rc<Equaliser>> {
        let cx = Rc::clone(b.cx());
        let lines = Lines {
            across: [50, 100, 200, 500, 1000, 2000, 5000, 10_000]
                .map(|hz: u32| {
                    let text = match hz {
                        1000.. => trf("{} kHz", &[&(hz / 1000)]),
                        _ => trf("{} Hz", &[&hz]),
                    };
                    (across(hz.into()), text)
                })
                .to_vec(),
            up: [-12.0f32, -6.0, 0.0, 6.0, 12.0]
                .map(|db| (up(db), gained(db.into())))
                .to_vec(),
        };
        let editor = CurveEditor::new(&cx, b.tree(), tr("Tone curve"), HIGH_DIP, lines)?;
        editor.on_move(|(i, x, y)| {
            let db = (y * 2.0 - 1.0) * MOST;
            change(|k| simple::draw(k, i, hz_at(x) as f32, half(db) as f32));
        });
        b.live(editor.clone());

        let band = Rc::new(Cell::new(0));
        let names: Vec<String> = (1..=BANDS).map(|n| n.to_string()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let bands = Segmented::new(&cx, b.tree(), tr("Band"), &names, 0)?;
        b.live(bands.clone());

        let on = Toggle::new(&cx, b.tree(), "")?;
        let of = Rc::clone(&band);
        on.on_change(move |on| set(&of, |b| b.on = on));

        let layer = b.layer().clone();
        let names: Vec<String> = SHAPES.map(|(_, n)| tr(n).to_owned()).to_vec();
        let shape = Select::new(&cx, &layer, b.tree(), tr("Kind of band"), &names, None)?;
        let of = Rc::clone(&band);
        shape.on_change(move |i| {
            if let Some((shape, _)) = SHAPES.get(i) {
                set(&of, |b| b.shape = *shape);
            }
        });
        b.live(shape.clone());

        let mut slider =
            |name, range: [f64; 4], words: fn(f64) -> String, to: fn(&mut Band, f64)| {
                let [min, max, step, comes] = range;
                let range = Range {
                    min,
                    max,
                    value: comes,
                    step,
                };
                let slider = Slider::new(&cx, b.tree(), tr(name), range)?
                    .width(b.tree(), SLIDER)
                    .default_value(comes)
                    .format(words);
                let of = Rc::clone(&band);
                slider.on_change(move |v| set(&of, |b| to(b, v)));
                let (node, figure) = figured(b, &slider);
                Result::Ok((node, slider, figure))
            };
        let (hz_node, hz, hz_figure) = slider(
            "Pitch",
            [0.0, 100.0, 0.5, 50.0],
            |v| hertz(rounded(along(v, LOW, HIGH))),
            |b, v| b.hz = rounded(along(v, LOW, HIGH)) as f32,
        )?;
        let most = f64::from(MOST);
        let (db_node, db, db_figure) = slider(
            "Louder or quieter there",
            [-most, most, 0.5, 0.0],
            gained,
            |b, v| b.db = v as f32,
        )?;
        let (wide_node, wide, wide_figure) = slider(
            "Narrow",
            [0.0, 100.0, 1.0, 33.0],
            |v| format!("{:.1}", along(v, WIDE.0, WIDE.1)),
            |b, v| b.q = along(v, WIDE.0, WIDE.1) as f32,
        )?;

        let mut row = |name, says, trailing| -> Result<SettingRow> {
            Ok(
                SettingRow::new(&cx, b.tree(), None, tr(name), Some(tr(says)), trailing)?
                    .wrap(b.tree()),
            )
        };
        let rows = vec![
            row(
                "Band",
                "The point that is lit in the curve.",
                Trailing::Control(bands.node()),
            )?,
            row(
                "This band is on",
                "Off, it changes nothing, and keeps its place.",
                Trailing::Toggle(on.clone()),
            )?,
            row(
                "Kind of band",
                "A bell changes what is around it, a shelf all that is beyond it.",
                Trailing::Control(shape.node()),
            )?,
            row(
                "Pitch",
                "Low is the body of a voice, high its edge.",
                Trailing::Control(hz_node),
            )?,
            row(
                "Louder or quieter there",
                "Quieter sounds more natural than louder.",
                Trailing::Control(db_node),
            )?,
            row(
                "Narrow",
                "Higher takes less of what is beside it.",
                Trailing::Control(wide_node),
            )?,
        ];
        let tone = Rc::new(Equaliser {
            editor,
            rows,
            bands,
            band,
            on,
            shape,
            hz: (hz, hz_figure),
            db: (db, db_figure),
            wide: (wide, wide_figure),
            picked: Handler::default(),
        });
        for picked in [true, false] {
            let weak = Rc::downgrade(&tone);
            let pick = move |i: usize| {
                if let Some(Err(e)) = weak.upgrade().map(|t| t.pick(i)) {
                    log(&e);
                }
            };
            if picked {
                tone.editor.on_pick(pick);
            } else {
                tone.bands.on_change(pick);
            }
        }
        Ok(tone)
    }

    fn pick(&self, i: usize) -> Result<()> {
        self.band.set(i);
        self.editor.choose(i)?;
        self.bands.select(i)?;
        self.show(&kept())?;
        self.picked.call(());
        Ok(())
    }

    /// `f` runs when another band is chosen: other rows have a place.
    pub fn on_pick(&self, f: impl Fn() + 'static) {
        self.picked.set(move |()| f());
    }

    /// Which of its rows have a place now.
    pub fn counts(&self, k: &Kept) -> Vec<bool> {
        let band = k.sound.bands.get(self.band.get());
        let on = band.is_some_and(|b| b.on);
        let lifts = band.is_some_and(|b| lifts(b.shape));
        vec![true, true, on, on, on && lifts, on]
    }
}

impl Shows for Equaliser {
    fn show(&self, k: &Kept) -> Result<()> {
        let i = self.band.get();
        self.editor.set(heights(k), points(k), &said(k, i))?;
        let Some(b) = k.sound.bands.get(i) else {
            return Ok(());
        };
        self.on.set_on(b.on)?;
        self.shape
            .set_chosen(SHAPES.iter().position(|(s, _)| *s == b.shape))?;
        let hz = f64::from(b.hz);
        let all = [
            (&self.hz, place(hz, LOW, HIGH), hertz(hz.round())),
            (&self.db, b.db.into(), gained(half(b.db))),
            (
                &self.wide,
                place(b.q.into(), WIDE.0, WIDE.1),
                format!("{:.1}", b.q),
            ),
        ];
        for ((slider, figure), v, text) in all {
            figure.set_text(&text)?;
            if !slider.dragged() {
                slider.set_value(v)?;
            }
        }
        Ok(())
    }
}

/// A spectrum as shares of the plot.
fn wave(points: &vanta_audio::spectrum::Points) -> Vec<f32> {
    let one = |db: &f32| ((db - FLOOR) / (TOP - FLOOR)).clamp(0.0, 1.0);
    points.iter().map(one).collect()
}

impl Hears for Equaliser {
    fn hear(&self, now: &Now) -> Result<()> {
        match &now.heard {
            Some(h) => self.editor.set_waves(&wave(&h.before), &wave(&h.after)),
            None => self.editor.set_waves(&[], &[]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_audio::eq::Preset;
    use vanta_audio::settings::Profile;

    #[test]
    fn a_point_goes_where_it_is_put() {
        let mut k = Kept::from(Profile::Chat);
        for (hz, db) in [(50.0, 6.0), (1000.0, -12.0), (12_000.0, 0.5)] {
            let (x, y) = (across(hz), up(db));
            let got = (y * 2.0 - 1.0) * MOST;
            k.change(|k| simple::draw(k, 1, hz_at(x) as f32, half(got) as f32));
            let band = k.sound.bands[1];
            assert_eq!((band.hz, band.db), (hz as f32, db));
            let p = points(&k)[1];
            assert!((p.x - x).abs() < 0.005 && (p.y - y).abs() < 1e-4, "{p:?}");
        }
    }

    #[test]
    fn the_curve_is_flat_while_the_equaliser_is_off() {
        let mut k = Kept::from(Profile::Chat);
        k.change(|k| simple::take(k, Preset::Flat));
        assert!(heights(&k).iter().all(|h| *h == 0.5));
        assert!(points(&k).iter().all(|p| !p.on));
        k.change(|k| simple::take(k, Preset::Podcast));
        let heights = heights(&k);
        assert_eq!(heights.len(), POINTS);
        assert!(heights.iter().any(|h| *h > 0.52) && heights.iter().any(|h| *h < 0.48));
    }

    #[test]
    fn a_band_says_what_it_does() {
        let mut k = Kept::from(Profile::Chat);
        k.change(|k| simple::draw(k, 2, 3200.0, 2.0));
        assert_eq!(said(&k, 2), "Band 3: 3200 Hz, +2 dB");
        k.sound.bands[2].shape = Shape::Notch;
        assert_eq!(said(&k, 2), "Band 3: 3200 Hz");
        k.sound.bands[2].on = false;
        assert_eq!(said(&k, 2), "Band 3: off");
    }
}
