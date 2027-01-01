//! Magnify on hover (`04` S1.8): the app under the pointer grows and its
//! neighbours make room, as a dock's do. The maths are Muelle's
//! (`crates/muelle-core/src/magnify.rs`, MIT; `THIRD_PARTY.md`): the bar
//! stretches round the pointer like an elastic band, `1 + a·f(d/R)` at a
//! distance `d`, `f` the inverted smoothstep `1 − 3d² + 2d³`; its integral
//! has a closed form, so each app's place follows from its own centre,
//! without jumps or overlaps. What is under the pointer stays under it (the
//! band is held there, not by the row's middle as Muelle's is): the row
//! never moves sideways as the pointer comes, and the pointer is over the
//! same app at rest and grown. How many neighbours grow and how much the
//! app under the pointer does are the look's; the effect comes and goes
//! with Muelle's spring (ω 28, critically damped).
//!
//! In the bar, unlike a dock, nothing leaves the bar's depth: an icon grows
//! from its middle, at most to the depth, and the row keeps the band's room
//! at each end ([`Band::room`]) as Muelle sizes its window once with that
//! room.
//!
//! It runs on the compositor ([`Live`]): the pointer's place and how far
//! the effect has come are in a property set; each app's place and its
//! icon's size are expressions of them, every frame, off the UI thread.

use std::cell::Cell;
use std::rc::Rc;

use vanta_core::bar_look::BarLook;
use vanta_ui::motion::Spring;
use vanta_ui::widgets::Context;
use windows::core::{Interface, Result, HSTRING};
use windows::UI::Composition::{CompositionPropertySet, Visual};
use windows_numerics::{Matrix4x4, Vector3};

use super::bar_parts::Metrics;

/// Muelle's spring for the effect coming and going: ω 28, critically
/// damped (a period of 2π/28 s).
pub const SPRING: Spring = Spring {
    damping: 1.0,
    period: std::f32::consts::TAU / 28.0,
};

/// The band: how far it reaches and how much the icon under the pointer
/// grows, DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub range: f32,
    pub max_scale: f32,
}

impl Band {
    /// The band `look` asks for: none while magnifying is off or by
    /// nothing, or when an icon is as large as the bar is deep.
    pub fn of(look: &BarLook) -> Option<Self> {
        if !look.magnify {
            return None;
        }
        let m = Metrics::of(look);
        let look = look.clamped();
        let max_scale = (f32::from(look.magnify_by) / 100.0).min(m.depth / m.icon);
        // The first app that does not grow is one slot past the last that
        // does.
        (max_scale > 1.0).then_some(Self {
            range: (f32::from(look.magnify_reach) + 1.0) * m.slot,
            max_scale,
        })
    }

    /// The room kept at each end of the row: as far as an end moves out.
    pub fn room(&self) -> f32 {
        // R·F(1), F(1) being 1/2.
        ((self.max_scale - 1.0) * self.range / 2.0).ceil()
    }
}

/// `f(d) = 1 − 3d² + 2d³`: 1 under the pointer, 0 from `d = 1` on.
fn falloff(d: f32) -> f32 {
    let d = d.abs().min(1.0);
    1.0 - 3.0 * d * d + 2.0 * d * d * d
}

/// The integral of [`falloff`] from 0 to `u`: odd, ±½ from `|u| = 1` on.
fn falloff_integral(u: f32) -> f32 {
    let d = u.abs().min(1.0);
    (d - d * d * d + d * d * d * d / 2.0).copysign(u)
}

/// Each app's centre and scale, the row's resting centres being `centres`,
/// the pointer at `cursor`, the effect `amount` of the way in (0 resting,
/// 1 whole).
pub fn magnify(centres: &[f32], cursor: f32, amount: f32, band: &Band) -> Vec<(f32, f32)> {
    let strength = (band.max_scale - 1.0) * amount;
    let range = band.range.max(f32::EPSILON);
    let shift = |x: f32| strength * range * falloff_integral((x - cursor) / range);
    centres
        .iter()
        .map(|&c| (c + shift(c), 1.0 + strength * falloff((c - cursor) / range)))
        .collect()
}

// ------------------------------------------------- on the compositor

/// [`falloff_integral`] in an expression, of a distance `d` already at
/// most 1 and its sign `g`.
fn integral_text(d: &str, g: &str) -> String {
    format!("{g} * ({d} - Pow({d}, 3) + Pow({d}, 4) / 2)")
}

/// The distance from the pointer, at most 1, of what rests at `x`, in an
/// expression of the shared set `p` (`x` the pointer, `r` the reach).
fn distance_text(x: &str) -> String {
    format!("Min(Abs(({x} - p.x) / p.r), 1)")
}

/// The sign of what rests at `x` from the pointer, in an expression.
fn sign_text(x: &str) -> String {
    format!("({x} < p.x ? -1 : 1)")
}

/// The magnifying of one bar's apps on the compositor (see the module).
/// The compositor takes short expressions only: each app's distance and
/// sign from the pointer are worked out once in a set of its own, and the
/// app's place and size from them.
pub struct Live {
    cx: Rc<Context>,
    band: Band,
    /// `x`, `a`, `s`, `r` and `k` (the largest scale).
    props: CompositionPropertySet,
    /// The pointer is over an app.
    over: Cell<bool>,
}

/// An app's own sets: `c`, its resting centre; `d` and `g`, its distance
/// and sign from the pointer.
pub struct Bound {
    own: CompositionPropertySet,
    _from: CompositionPropertySet,
}

impl Bound {
    /// The app rests with its centre at `x` (DIPs, in the window).
    pub fn set_centre(&self, x: f32) -> Result<()> {
        self.own.InsertScalar(&HSTRING::from("c"), x)
    }
}

impl Live {
    pub fn new(cx: &Rc<Context>, band: Band) -> Result<Self> {
        let c = cx.ui.compositor();
        let props = c.CreatePropertySet()?;
        for (name, v) in [
            ("x", 0.0),
            ("a", 0.0),
            ("s", band.max_scale - 1.0),
            ("r", band.range),
            ("k", band.max_scale),
        ] {
            props.InsertScalar(&HSTRING::from(name), v)?;
        }
        Ok(Self {
            cx: Rc::clone(cx),
            band,
            props,
            over: Cell::new(false),
        })
    }

    pub fn band(&self) -> Band {
        self.band
    }

    /// An app's button and its icon follow the band: the button moves
    /// along the row, the icon (`size` DIPs square, drawn at the largest
    /// scale) grows from its middle.
    pub fn bind(&self, button: &Visual, icon: &Visual, size: f32) -> Result<Bound> {
        let motion = self.cx.motion();
        let c = self.cx.ui.compositor();
        let own = c.CreatePropertySet()?;
        own.InsertScalar(&HSTRING::from("c"), 0.0)?;
        let from = c.CreatePropertySet()?;
        let p: windows::UI::Composition::CompositionObject = self.props.cast()?;
        let q: windows::UI::Composition::CompositionObject = own.cast()?;
        for (name, text) in [("d", distance_text("q.c")), ("g", sign_text("q.c"))] {
            from.InsertScalar(&HSTRING::from(name), 0.0)?;
            from.StartAnimation(
                &HSTRING::from(name),
                &motion.expression(&text, &[("p", &p), ("q", &q)])?,
            )?;
        }
        let refs = [("p", p), ("w", from.cast()?)];
        let refs: Vec<(&str, &windows::UI::Composition::CompositionObject)> =
            refs.iter().map(|(n, o)| (*n, o)).collect();
        let along = format!(
            "Matrix4x4.CreateTranslation(Vector3(p.s * p.a * p.r * {}, 0, 0))",
            integral_text("w.d", "w.g")
        );
        button.StartAnimation(
            &HSTRING::from("TransformMatrix"),
            &motion.expression(&along, &refs)?,
        )?;
        let k = "(1 + p.s * p.a * (1 - 3 * w.d * w.d + 2 * Pow(w.d, 3))) / p.k";
        icon.SetCenterPoint(Vector3 {
            X: size / 2.0,
            Y: size / 2.0,
            Z: 0.0,
        })?;
        icon.StartAnimation(
            &HSTRING::from("Scale"),
            &motion.expression(&format!("Vector3({k}, {k}, 1)"), &refs)?,
        )?;
        Ok(Bound { own, _from: from })
    }

    /// The pointer is at `x` (DIPs, in the window) over the row's apps.
    pub fn point(&self, x: f32) -> Result<()> {
        self.props.InsertScalar(&HSTRING::from("x"), x)?;
        self.hover(true)
    }

    /// The pointer came over the row's apps or left them: the effect comes
    /// or goes.
    pub fn hover(&self, on: bool) -> Result<()> {
        if self.over.replace(on) == on {
            return Ok(());
        }
        let to = if on { 1.0 } else { 0.0 };
        let motion = self.cx.motion();
        let a = HSTRING::from("a");
        if motion.reduced() {
            self.props.StopAnimation(&a)?;
            return self.props.InsertScalar(&a, to);
        }
        self.props
            .StartAnimation(&a, &motion.spring(SPRING, None, to)?)
    }
}

/// Puts a button and its icon back as they rest: no band.
pub fn unbind(button: &Visual, icon: &Visual) -> Result<()> {
    button.StopAnimation(&HSTRING::from("TransformMatrix"))?;
    button.SetTransformMatrix(Matrix4x4::translation(0.0, 0.0, 0.0))?;
    icon.StopAnimation(&HSTRING::from("Scale"))?;
    icon.SetScale(Vector3 {
        X: 1.0,
        Y: 1.0,
        Z: 1.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Muelle's own test values: a reach of 210 and 1.6 at most.
    const BAND: Band = Band {
        range: 210.0,
        max_scale: 1.6,
    };
    /// Muelle's default dock: icons of 48 with a gap of 4 after 8 of
    /// padding.
    const ICON: f32 = 48.0;
    const GAP: f32 = 4.0;
    const PADDING: f32 = 8.0;

    fn dock(icons: usize) -> (Vec<f32>, f32) {
        let centres = (0..icons)
            .map(|i| PADDING + i as f32 * (ICON + GAP) + ICON / 2.0)
            .collect();
        let width = 2.0 * PADDING + icons as f32 * ICON + (icons - 1) as f32 * GAP;
        (centres, width)
    }

    fn rects(icons: usize, cursor: f32, amount: f32) -> Vec<(f32, f32)> {
        let (centres, _) = dock(icons);
        magnify(&centres, cursor, amount, &BAND)
            .into_iter()
            .map(|(c, k)| (c - ICON * k / 2.0, ICON * k))
            .collect()
    }

    #[test]
    fn at_rest_nothing_moves() {
        let (centres, _) = dock(8);
        let got = magnify(&centres, 100.0, 0.0, &BAND);
        assert!(got
            .iter()
            .zip(&centres)
            .all(|(&(c, k), &rest)| c == rest && k == 1.0));
    }

    #[test]
    fn the_app_under_the_pointer_reaches_the_largest_scale() {
        let (centres, _) = dock(8);
        let got = magnify(&centres, centres[3], 1.0, &BAND);
        assert!((got[3].1 - 1.6).abs() < 1e-3);
    }

    #[test]
    fn apps_out_of_reach_keep_their_size() {
        let (centres, _) = dock(12);
        let got = magnify(&centres, centres[0], 1.0, &BAND);
        assert_eq!(got[11].1, 1.0);
    }

    #[test]
    fn neighbours_never_overlap() {
        let (_, width) = dock(12);
        let overlaps = (0..=width as usize).step_by(7).any(|cursor| {
            rects(12, cursor as f32, 1.0)
                .windows(2)
                .any(|pair| pair[0].0 + pair[0].1 > pair[1].0 + 1e-3)
        });
        assert!(!overlaps);
    }

    /// What is under the pointer stays there however far the effect has
    /// come: the row does not move sideways.
    #[test]
    fn what_is_under_the_pointer_stays_under_it() {
        for cursor in [0.0, 137.0, 300.0, 620.0] {
            for amount in [0.0, 0.3, 1.0] {
                assert_eq!(magnify(&[cursor], cursor, amount, &BAND)[0].0, cursor);
            }
        }
    }

    /// The row's ends never go out farther than the room kept for them.
    #[test]
    fn the_row_stays_in_its_room() {
        let (_, width) = dock(12);
        for cursor in (0..=width as usize).step_by(5) {
            let got = magnify(&[0.0, width], cursor as f32, 1.0, &BAND);
            assert!(got[0].0 <= 0.0 && got[0].0 >= -BAND.room(), "{cursor}");
            assert!(got[1].0 >= width && got[1].0 <= width + BAND.room());
        }
    }

    /// As many neighbours as asked for grow with the app the pointer is on.
    #[test]
    fn the_reach_is_counted_in_neighbours() {
        for reach in 0..=3u8 {
            let look = BarLook {
                magnify: true,
                magnify_by: 180,
                magnify_reach: reach,
                ..BarLook::default()
            };
            let band = Band::of(&look).unwrap();
            let slot = Metrics::of(&look).slot;
            let centres: Vec<f32> = (0..9).map(|i| i as f32 * slot).collect();
            let grown = magnify(&centres, centres[4], 1.0, &band)
                .iter()
                .filter(|(_, k)| *k > 1.0 + 1e-4)
                .count();
            assert_eq!(grown, 1 + 2 * usize::from(reach));
        }
    }

    #[test]
    fn the_band_stays_inside_the_bar_s_depth() {
        let mut look = BarLook {
            magnify: true,
            ..BarLook::default()
        };
        // Windows' bar: 48 deep, icons of 24.
        let band = Band::of(&look).unwrap();
        assert!((band.max_scale - 1.6).abs() < 1e-6);
        assert_eq!(band.range, 3.0 * 44.0);
        look.magnify_by = 200;
        assert_eq!(Band::of(&look).unwrap().max_scale, 2.0);
        // Icons of 32 there: to the bar's depth.
        look.icon = 32;
        let band = Band::of(&look).unwrap();
        let m = Metrics::of(&look);
        assert!((band.max_scale - 1.5).abs() < 1e-6);
        assert!(m.icon * band.max_scale <= m.depth);
        // By nothing, or off: no band.
        look.magnify_by = 100;
        assert_eq!(Band::of(&look), None);
        look.magnify_by = 160;
        look.magnify = false;
        assert_eq!(Band::of(&look), None);
    }

    #[test]
    fn the_compositor_s_expressions_are_the_same_maths() {
        assert_eq!(distance_text("q.c"), "Min(Abs((q.c - p.x) / p.r), 1)");
        assert_eq!(sign_text("q.c"), "(q.c < p.x ? -1 : 1)");
        assert_eq!(
            integral_text("w.d", "w.g"),
            "w.g * (w.d - Pow(w.d, 3) + Pow(w.d, 4) / 2)"
        );
        for u in [-1.5f32, -0.4, 0.0, 0.3, 0.9, 2.0] {
            let d = u.abs().min(1.0);
            let f = 1.0 - 3.0 * d * d + 2.0 * d * d * d;
            assert!((falloff(u) - f).abs() < 1e-6);
            let sign = if u < 0.0 { -1.0 } else { 1.0 };
            assert!(
                (falloff_integral(u) - sign * (d - d * d * d + d * d * d * d / 2.0)).abs() < 1e-6
            );
        }
    }
}
