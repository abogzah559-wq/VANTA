//! The weather's pictures (`04` S3): twelve conditions by day and by
//! night, drawn for VANTA in Lucide's 24-unit box with `02` §6's stroke
//! (round caps and joins, 1.5 DIP on a 20-DIP box and in proportion at
//! other sizes) and two tones to each body ([`tone`]): the sun or the moon
//! where the sky shows, the clouds a tone darker at night
//! (`_dev/decisions.md`). Partly cloudy is his picture: the sun high at the
//! start, a cloud over its lower end.
//!
//! A picture is parts, each an outline filled and stroked in its own
//! colours, painted in order (the sun, then the cloud over it).

use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::PI;
use std::rc::Rc;

use vanta_core::weather::Condition;
use vanta_ui::icon::{self, Outline, LUCIDE_BOX};
use vanta_ui::tokens::{icon::BOX, icon::STROKE, weather as tone, Color};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;

/// One part of a picture.
struct Part {
    outline: Outline,
    fill: Option<Color>,
    stroke: Option<Color>,
}

/// A picture's key: its condition, by day, on a light surface.
type Key = (Condition, bool, bool);

thread_local! {
    static PICTURES: RefCell<HashMap<Key, Rc<Vec<Part>>>> = RefCell::default();
}

/// Numbers in a path, to two places.
fn n(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".to_owned()
    } else {
        s.to_owned()
    }
}

/// A cloud of three rounds on a flat foot, its box 4–21.5 by 6–19 at
/// `s` = 1, scaled by `s` and moved by `dx`, `dy`.
fn cloud(dx: f32, dy: f32, s: f32) -> String {
    let p = |x: f32, y: f32| format!("{} {}", n(x * s + dx), n(y * s + dy));
    let r = |v: f32| n(v * s);
    format!(
        "M{} A{} {} 0 0 1 {} A{} {} 0 0 1 {} A{} {} 0 0 1 {} Z",
        p(8.0, 19.0),
        r(4.0),
        r(4.0),
        p(7.013, 11.123),
        r(5.5),
        r(5.5),
        p(17.813, 10.074),
        r(4.5),
        r(4.5),
        p(17.0, 19.0),
    )
}

/// The sun's disc at `(cx, cy)`, `r` across its half.
fn disc(cx: f32, cy: f32, r: f32) -> String {
    format!(
        "M{} {} A{} {} 0 1 1 {} {} A{} {} 0 1 1 {} {} Z",
        n(cx - r),
        n(cy),
        n(r),
        n(r),
        n(cx + r),
        n(cy),
        n(r),
        n(r),
        n(cx - r),
        n(cy)
    )
}

/// The sun's eight rays round `(cx, cy)`, from `from` to `to`.
fn rays(cx: f32, cy: f32, from: f32, to: f32) -> String {
    (0..8)
        .map(|i| {
            let a = i as f32 * PI / 4.0;
            let (x, y) = (a.cos(), a.sin());
            format!(
                "M{} {} L{} {}",
                n(cx + x * from),
                n(cy + y * from),
                n(cx + x * to),
                n(cy + y * to)
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A crescent moon in the round at `(cx, cy)`, `r` across its half, lit
/// on the start side: the round less a bite from its upper end.
fn moon(cx: f32, cy: f32, r: f32) -> String {
    // The bite: a round 0.8 r across, its centre 0.5 r along and 0.45 r
    // up; the two meet at `a` and `b`.
    let (a, b) = (
        (cx + 0.9822 * r, cy + 0.1885 * r),
        (cx - 0.0844 * r, cy - 0.9965 * r),
    );
    let bite = 0.8 * r;
    format!(
        "M{} {} A{} {} 0 1 1 {} {} A{} {} 0 0 0 {} {} Z",
        n(a.0),
        n(a.1),
        n(r),
        n(r),
        n(b.0),
        n(b.1),
        n(bite),
        n(bite),
        n(a.0),
        n(a.1)
    )
}

/// Lines, each `(x1, y1, x2, y2)`.
fn lines(all: &[(f32, f32, f32, f32)]) -> String {
    all.iter()
        .map(|&(a, b, c, d)| format!("M{} {} L{} {}", n(a), n(b), n(c), n(d)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A snowflake: three strokes through `(cx, cy)`, `r` long each way.
fn flake(cx: f32, cy: f32, r: f32) -> String {
    (0..3)
        .map(|i| {
            let a = PI / 2.0 + i as f32 * PI / 3.0;
            let (x, y) = (a.cos() * r, a.sin() * r);
            format!("M{} {} L{} {}", n(cx - x), n(cy - y), n(cx + x), n(cy + y))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn part(d: &str, fill: Option<Color>, stroke: Option<Color>) -> Part {
    let filled = if fill.is_some() { " fill=\"1\"" } else { "" };
    let svg = format!("<path d=\"{d}\"{filled}/>");
    Part {
        // Paths written here: one that does not read is a bug of this
        // file, caught by its test.
        outline: Outline::from_svg(&svg).unwrap_or_default(),
        fill,
        stroke,
    }
}

/// The parts of `condition`'s picture by day (`day`) or night, for a
/// light surface (`light`) or a dark one.
fn parts(condition: Condition, day: bool, light: bool) -> Vec<Part> {
    use Condition::*;
    let (cloud_fill, shade_fill) = if day {
        (tone::CLOUD, tone::CLOUD_SHADE)
    } else {
        (tone::NIGHT_CLOUD, tone::NIGHT_SHADE)
    };
    let edge = if light {
        tone::EDGE_ON_LIGHT
    } else {
        tone::EDGE
    };
    let snow = if light {
        tone::SNOW_ON_LIGHT
    } else {
        tone::SNOW
    };
    let fog = if light {
        tone::EDGE_ON_LIGHT
    } else {
        tone::FOG
    };
    let (sun_deep, moon_deep, wet) = if light {
        (
            tone::SUN_DEEP_ON_LIGHT,
            tone::MOON_DEEP_ON_LIGHT,
            tone::RAIN_ON_LIGHT,
        )
    } else {
        (tone::SUN_DEEP, tone::MOON_DEEP, tone::RAIN)
    };
    // The sun (its disc, then its rays) or the moon.
    let body = |cx: f32, cy: f32, r: f32, from: f32, to: f32| -> Vec<Part> {
        if day {
            vec![
                part(&rays(cx, cy, from, to), None, Some(sun_deep)),
                part(&disc(cx, cy, r), Some(tone::SUN), Some(sun_deep)),
            ]
        } else {
            // The moon as large as the sun's rays reach.
            vec![part(
                &moon(cx, cy, r * 1.3),
                Some(tone::MOON),
                Some(moon_deep),
            )]
        }
    };
    let front = |dx: f32, dy: f32, s: f32| part(&cloud(dx, dy, s), Some(cloud_fill), Some(edge));
    let back = |dx: f32, dy: f32, s: f32| part(&cloud(dx, dy, s), Some(shade_fill), Some(edge));
    // The cloud over rain, snow and the rest: high in the box.
    let high = |fill: Color| part(&cloud(1.0, -2.4, 0.9), Some(fill), Some(edge));
    let rain = |all: &[(f32, f32, f32, f32)]| part(&lines(all), None, Some(wet));
    match condition {
        Clear if day => body(12.0, 12.0, 5.0, 7.5, 10.0),
        Clear => vec![part(
            &moon(12.0, 12.0, 9.0),
            Some(tone::MOON),
            Some(moon_deep),
        )],
        MostlyClear => {
            let mut p = body(10.0, 10.0, 5.0, 6.8, 8.8);
            p.push(front(9.7, 10.2, 0.62));
            p
        }
        PartlyCloudy => {
            let mut p = body(11.0, 10.5, 6.2, 7.6, 9.4);
            p.push(front(2.6, 4.8, 0.95));
            p
        }
        Cloudy => vec![back(6.0, -0.5, 0.75), front(-2.2, 3.6, 0.95)],
        Fog => vec![
            high(cloud_fill),
            part(
                &lines(&[(5.0, 17.5, 19.0, 17.5), (7.0, 21.0, 21.0, 21.0)]),
                None,
                Some(fog),
            ),
        ],
        Drizzle => vec![
            high(cloud_fill),
            rain(&[
                (8.5, 17.5, 8.0, 19.0),
                (13.0, 17.5, 12.5, 19.0),
                (17.5, 17.5, 17.0, 19.0),
                (10.5, 21.0, 10.0, 22.5),
                (15.0, 21.0, 14.5, 22.5),
            ]),
        ],
        Rain => vec![
            high(cloud_fill),
            rain(&[
                (8.5, 17.0, 7.0, 21.5),
                (12.5, 17.0, 11.0, 21.5),
                (16.5, 17.0, 15.0, 21.5),
            ]),
        ],
        HeavyRain => vec![
            high(shade_fill),
            rain(&[
                (7.0, 16.5, 5.0, 22.5),
                (11.0, 16.5, 9.0, 22.5),
                (15.0, 16.5, 13.0, 22.5),
                (19.0, 16.5, 17.0, 22.5),
            ]),
        ],
        // Rain and a snowflake between: ice falling (a round pellet read
        // as a letter at 20 DIP).
        FreezingRain => vec![
            high(cloud_fill),
            rain(&[(7.5, 17.0, 6.0, 21.5), (17.5, 17.0, 16.0, 21.5)]),
            part(&flake(12.0, 19.8, 2.2), None, Some(snow)),
        ],
        Snow => vec![
            high(cloud_fill),
            part(
                &[
                    flake(7.2, 19.4, 2.1),
                    flake(12.5, 20.9, 2.1),
                    flake(17.8, 19.4, 2.1),
                ]
                .join(" "),
                None,
                Some(snow),
            ),
        ],
        Showers => {
            let mut p = body(8.2, 8.2, 3.8, 5.3, 6.6);
            p.push(front(3.3, -0.6, 0.85));
            p.push(rain(&[(11.0, 18.0, 9.5, 22.0), (16.0, 18.0, 14.5, 22.0)]));
            p
        }
        // The bolt one filled tone, as the rain is one: an edge round so
        // narrow a shape left no fill inside it. It starts under the
        // cloud's foot.
        Thunderstorm => vec![
            high(shade_fill),
            part(
                "M14.2 15.6 L8.8 20.4 L12.2 20.4 L10.6 23.1 L16.8 18.4 L13.4 18.4 L15.4 15.6 Z",
                Some(if light { sun_deep } else { tone::SUN }),
                None,
            ),
        ],
    }
}

/// Paints `condition`'s picture by day (`day`) or night in a square of
/// `size` DIPs whose top-left corner is at `origin`, for a light surface
/// (`light`) or a dark one.
pub fn paint(
    dc: &ID2D1DeviceContext,
    condition: Condition,
    day: bool,
    light: bool,
    origin: (f32, f32),
    size: f32,
) -> Result<()> {
    let key = (condition, day, light);
    let picture = PICTURES.with(|p| {
        Rc::clone(
            p.borrow_mut()
                .entry(key)
                .or_insert_with(|| Rc::new(parts(condition, day, light))),
        )
    });
    let width = STROKE * size / BOX;
    for p in picture.iter() {
        icon::paint(
            dc,
            &p.outline,
            LUCIDE_BOX,
            origin,
            size,
            p.fill,
            p.stroke.map(|c| (c, width)),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_ui::icon::Segment;

    /// The smallest box holding the curves themselves (not their control
    /// points): left, top, right, bottom.
    fn drawn(o: &Outline) -> [f32; 4] {
        let mut r = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        let mut add = |p: [f32; 2]| {
            r = [
                r[0].min(p[0]),
                r[1].min(p[1]),
                r[2].max(p[0]),
                r[3].max(p[1]),
            ];
        };
        for f in &o.figures {
            let mut from = f.start;
            add(from);
            for s in &f.segments {
                match *s {
                    Segment::Line(p) => {
                        add(p);
                        from = p;
                    }
                    Segment::Cubic(a, b, p) => {
                        for i in 1..=20 {
                            let t = i as f32 / 20.0;
                            let u = 1.0 - t;
                            let at = |k: usize| {
                                u * u * u * from[k]
                                    + 3.0 * u * u * t * a[k]
                                    + 3.0 * u * t * t * b[k]
                                    + t * t * t * p[k]
                            };
                            add([at(0), at(1)]);
                        }
                        from = p;
                    }
                }
            }
        }
        r
    }

    #[test]
    fn every_picture_reads_and_stays_in_its_box() {
        for c in Condition::ALL {
            for day in [true, false] {
                for light in [true, false] {
                    let all = parts(c, day, light);
                    assert!(!all.is_empty(), "{c:?}");
                    for p in &all {
                        assert!(!p.outline.figures.is_empty(), "{c:?} {day}");
                        let [x0, y0, x1, y1] = drawn(&p.outline);
                        // The stroke's half (0.9 units) still inside.
                        assert!(
                            x0 >= 0.9 && y0 >= 0.9 && x1 <= 23.1 && y1 <= 23.1,
                            "{c:?} day {day}: {:?}",
                            drawn(&p.outline)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_sky_shows_by_day_and_by_night_where_it_should() {
        let has = |c: Condition, day: bool, colour: Color| {
            parts(c, day, false).iter().any(|p| p.fill == Some(colour))
        };
        for c in Condition::ALL {
            assert_eq!(
                has(c, true, tone::SUN) && c != Condition::Thunderstorm,
                c.sky()
            );
            assert_eq!(has(c, false, tone::MOON), c.sky());
        }
        // The clouds are a tone darker at night.
        assert!(has(Condition::Cloudy, true, tone::CLOUD));
        assert!(has(Condition::Cloudy, false, tone::NIGHT_CLOUD));
    }
}
