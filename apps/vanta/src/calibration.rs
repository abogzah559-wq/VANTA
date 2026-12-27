//! The guided calibration of one screen (`07` P4): its tests in order, what
//! each one's control is on this screen, the values they move, what changed
//! and whether the screen took it. Plain logic: the wizard
//! (`home::calibrate`) shows it and [`crate::display_control`] reaches the
//! screen.
//!
//! Each test is one of 0.1.0's Lagom-style patterns. Its control is the
//! one thing on this screen that changes what the pattern shows: the
//! screen's own brightness, contrast or sharpness over DDC/CI, Windows'
//! brightness on a built-in screen, the colour curve (black level, gamma,
//! warmth) or, in HDR, the values of the HDR profile. A test the PC cannot
//! change on this screen has no control: it is a check, and "Still not
//! right" says what to change in the screen's own menu.

use crate::display_control::ColorAdjust;

/// The quick check (three tests, about a minute) or the full calibration
/// (about five).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Quick,
    Full,
}

/// A test pattern and what it is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Test {
    /// Squares 1 to 20 above black.
    BlackLevel,
    /// Squares 20 to 1 below white.
    WhiteSaturation,
    /// Fine black and white lines with a patch for each gamma.
    Gamma,
    /// Each colour and grey in 32 steps.
    Contrast,
    /// Fine lines and edges.
    Sharpness,
    /// Smooth ramps of grey and colour.
    Banding,
    /// Neutral greys, dark to light.
    Temperature,
    /// HDR: squares just above the darkest black.
    HdrBlack,
    /// HDR: a small bright pattern on a bright patch.
    HdrPeak,
    /// HDR: the same over the whole screen.
    HdrFull,
    /// HDR: saturated colours.
    HdrSaturation,
}

/// What a screen lets the PC set, read as the wizard starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Can {
    /// The screen's own over DDC/CI: (lowest, now, highest).
    pub brightness: Option<(u32, u32, u32)>,
    pub contrast: Option<(u32, u32, u32)>,
    pub sharpness: Option<(u32, u32, u32)>,
    /// Windows' brightness of a built-in screen, 0 to 100, now.
    pub panel: Option<u32>,
    /// HDR is on: the HDR tests, whose answers go into an HDR profile.
    pub hdr: bool,
}

/// What a test's slider moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// The screen's own, over DDC/CI.
    Brightness,
    Contrast,
    Sharpness,
    /// Windows' brightness of a built-in screen.
    Panel,
    /// The colour curve.
    Black,
    Gamma,
    Warmth,
    /// The HDR profile's.
    HdrBlack,
    HdrPeak,
    HdrFull,
    HdrSaturation,
}

/// Whether a DDC/CI value can move at all.
fn moves(v: Option<(u32, u32, u32)>) -> bool {
    v.is_some_and(|(low, _, high)| high > low)
}

/// The tests of `kind` on a screen that `can` this.
pub fn tests(kind: Kind, can: &Can) -> Vec<Test> {
    if can.hdr {
        // In HDR the colour curve does not apply: the HDR tests instead.
        return match kind {
            Kind::Quick => vec![Test::HdrBlack, Test::HdrPeak, Test::HdrSaturation],
            Kind::Full => vec![
                Test::HdrBlack,
                Test::HdrPeak,
                Test::HdrFull,
                Test::HdrSaturation,
            ],
        };
    }
    match kind {
        Kind::Quick => vec![Test::BlackLevel, Test::WhiteSaturation, Test::Gamma],
        Kind::Full => vec![
            Test::BlackLevel,
            Test::WhiteSaturation,
            Test::Gamma,
            Test::Contrast,
            Test::Sharpness,
            Test::Banding,
            Test::Temperature,
        ],
    }
}

/// The control of `test` on a screen that `can` this; none: a check.
pub fn control(test: Test, can: &Can) -> Option<Control> {
    match test {
        // The screen's own brightness sets its black; Windows' on a
        // built-in screen; else the curve lifts or lowers the darkest.
        Test::BlackLevel => Some(if moves(can.brightness) {
            Control::Brightness
        } else if can.panel.is_some() {
            Control::Panel
        } else {
            Control::Black
        }),
        // Only the screen itself sets how much of its light white gets:
        // the curve can only take light away.
        Test::WhiteSaturation => moves(can.contrast).then_some(Control::Contrast),
        Test::Gamma => Some(Control::Gamma),
        Test::Sharpness => moves(can.sharpness).then_some(Control::Sharpness),
        Test::Temperature => Some(Control::Warmth),
        Test::Contrast | Test::Banding => None,
        Test::HdrBlack => Some(Control::HdrBlack),
        Test::HdrPeak => Some(Control::HdrPeak),
        Test::HdrFull => Some(Control::HdrFull),
        Test::HdrSaturation => Some(Control::HdrSaturation),
    }
}

/// Everything the tests move, as it is now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Values {
    pub colour: ColorAdjust,
    /// −1 (cool) to 1 (warm): red and blue moved against each other.
    pub warmth: f32,
    pub brightness: Option<u32>,
    pub contrast: Option<u32>,
    pub sharpness: Option<u32>,
    pub panel: Option<u32>,
    /// Nits.
    pub hdr_black: f32,
    pub hdr_peak: f32,
    pub hdr_full: f32,
    /// 1 = as the content has it.
    pub hdr_saturation: f32,
}

/// How much red and blue move at the warmest or coolest.
const WARMTH: f32 = 0.15;

impl Values {
    /// As the screen is: its colour curve `colour` and what it reports.
    pub fn of(can: &Can, colour: ColorAdjust) -> Self {
        Self {
            colour,
            warmth: ((colour.red - colour.blue) / (2.0 * WARMTH)).clamp(-1.0, 1.0),
            brightness: can.brightness.map(|v| v.1),
            contrast: can.contrast.map(|v| v.1),
            sharpness: can.sharpness.map(|v| v.1),
            panel: can.panel,
            hdr_black: 0.1,
            hdr_peak: 600.0,
            hdr_full: 400.0,
            hdr_saturation: 1.0,
        }
    }

    /// `control`'s value, in the slider's numbers.
    pub fn get(&self, control: Control) -> f64 {
        let level = |v: Option<u32>| f64::from(v.unwrap_or(0));
        match control {
            Control::Brightness => level(self.brightness),
            Control::Contrast => level(self.contrast),
            Control::Sharpness => level(self.sharpness),
            Control::Panel => level(self.panel),
            Control::Black => f64::from((self.colour.black * 100.0).round()),
            Control::Gamma => f64::from(self.colour.gamma),
            Control::Warmth => f64::from((self.warmth * 100.0).round()),
            Control::HdrBlack => f64::from(self.hdr_black),
            Control::HdrPeak => f64::from(self.hdr_peak),
            Control::HdrFull => f64::from(self.hdr_full),
            Control::HdrSaturation => f64::from((self.hdr_saturation * 100.0).round()),
        }
    }

    /// Moves `control` to `v` (the slider's numbers).
    pub fn set(&mut self, control: Control, v: f64) {
        let v32 = v as f32;
        let level = v.round().max(0.0) as u32;
        match control {
            Control::Brightness => self.brightness = Some(level),
            Control::Contrast => self.contrast = Some(level),
            Control::Sharpness => self.sharpness = Some(level),
            Control::Panel => self.panel = Some(level.min(100)),
            Control::Black => self.colour.black = (v32 / 100.0).clamp(-0.15, 0.15),
            Control::Gamma => self.colour.gamma = v32.clamp(0.7, 1.4),
            Control::Warmth => {
                self.warmth = (v32 / 100.0).clamp(-1.0, 1.0);
                self.colour.red = 1.0 + WARMTH * self.warmth;
                self.colour.blue = 1.0 - WARMTH * self.warmth;
            }
            Control::HdrBlack => self.hdr_black = v32.clamp(0.0, 0.5),
            Control::HdrPeak => self.hdr_peak = v32.clamp(100.0, 2000.0),
            Control::HdrFull => self.hdr_full = v32.clamp(100.0, 2000.0),
            Control::HdrSaturation => self.hdr_saturation = (v32 / 100.0).clamp(0.5, 1.5),
        }
    }
}

/// A slider's range: lowest, highest, step.
pub fn range(control: Control, can: &Can) -> (f64, f64, f64) {
    let ddc = |v: Option<(u32, u32, u32)>| {
        let (low, _, high) = v.unwrap_or((0, 50, 100));
        (f64::from(low), f64::from(high), 1.0)
    };
    match control {
        Control::Brightness => ddc(can.brightness),
        Control::Contrast => ddc(can.contrast),
        Control::Sharpness => ddc(can.sharpness),
        Control::Panel => (0.0, 100.0, 1.0),
        Control::Black => (-15.0, 15.0, 1.0),
        Control::Gamma => (0.7, 1.4, 0.01),
        Control::Warmth => (-100.0, 100.0, 1.0),
        Control::HdrBlack => (0.0, 0.5, 0.005),
        Control::HdrPeak | Control::HdrFull => (100.0, 2000.0, 10.0),
        Control::HdrSaturation => (50.0, 150.0, 1.0),
    }
}

/// `control`'s value as the wizard writes it: "62", "+5", "1.10", "600"
/// (its [`unit`] beside it).
pub fn shown(control: Control, v: f64) -> String {
    match control {
        Control::Brightness | Control::Contrast | Control::Sharpness | Control::Panel => {
            format!("{v:.0}")
        }
        Control::Black | Control::Warmth => {
            if v.round() == 0.0 {
                "0".to_owned()
            } else {
                format!("{v:+.0}")
            }
        }
        Control::Gamma => format!("{v:.2}"),
        Control::HdrBlack => format!("{v:.3}"),
        Control::HdrPeak | Control::HdrFull | Control::HdrSaturation => format!("{v:.0}"),
    }
}

/// What a value is counted in, beside its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    None,
    Nits,
    Percent,
}

pub fn unit(control: Control) -> Unit {
    match control {
        Control::HdrBlack | Control::HdrPeak | Control::HdrFull => Unit::Nits,
        Control::HdrSaturation => Unit::Percent,
        _ => Unit::None,
    }
}

/// One value the calibration moved: what it was and what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub control: Control,
    pub before: String,
    pub after: String,
}

/// What `now` changed from `start`, for `controls` in order:
/// only what moved, in the wizard's numbers.
pub fn changes(start: &Values, now: &Values, controls: &[Control]) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    for &control in controls {
        if out.iter().any(|c| c.control == control) {
            continue;
        }
        let (before, after) = (
            shown(control, start.get(control)),
            shown(control, now.get(control)),
        );
        if before != after {
            out.push(Change {
                control,
                before,
                after,
            });
        }
    }
    out
}

/// Whether the curve read back from the graphics card is the one put on:
/// drivers keep fewer bits than the 16 asked for, so within a 64th.
pub fn same_ramp(put: &[[u16; 256]; 3], read: &[[u16; 256]; 3]) -> bool {
    put.iter()
        .zip(read)
        .all(|(a, b)| a.iter().zip(b).all(|(x, y)| x.abs_diff(*y) <= 1024))
}

/// What the read-back found for one thing set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checked {
    /// The screen or Windows has it.
    Took,
    /// It reports another level (which).
    Reports(u32),
    /// It has another curve or profile.
    Other,
    /// It did not answer.
    Silent,
}

/// A level read back against the one set.
pub fn check_level(set: u32, read: Option<u32>) -> Checked {
    match read {
        Some(r) if r == set => Checked::Took,
        Some(r) => Checked::Reports(r),
        None => Checked::Silent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ddc(now: u32) -> Option<(u32, u32, u32)> {
        Some((0, now, 100))
    }

    #[test]
    fn the_quick_check_has_three_tests_and_hdr_its_own() {
        let can = Can::default();
        assert_eq!(
            tests(Kind::Quick, &can),
            [Test::BlackLevel, Test::WhiteSaturation, Test::Gamma]
        );
        assert_eq!(tests(Kind::Full, &can).len(), 7);
        let hdr = Can {
            hdr: true,
            ..Can::default()
        };
        assert_eq!(tests(Kind::Quick, &hdr).len(), 3);
        assert_eq!(tests(Kind::Full, &hdr)[2], Test::HdrFull);
    }

    #[test]
    fn each_test_uses_what_this_screen_lets_the_pc_set() {
        // A screen over DDC/CI: its own brightness, contrast, sharpness.
        let screen = Can {
            brightness: ddc(50),
            contrast: ddc(75),
            sharpness: ddc(10),
            ..Can::default()
        };
        assert_eq!(
            control(Test::BlackLevel, &screen),
            Some(Control::Brightness)
        );
        assert_eq!(
            control(Test::WhiteSaturation, &screen),
            Some(Control::Contrast)
        );
        assert_eq!(control(Test::Sharpness, &screen), Some(Control::Sharpness));
        // A built-in screen: Windows' brightness; no contrast: a check.
        let laptop = Can {
            panel: Some(70),
            ..Can::default()
        };
        assert_eq!(control(Test::BlackLevel, &laptop), Some(Control::Panel));
        assert_eq!(control(Test::WhiteSaturation, &laptop), None);
        assert_eq!(control(Test::Sharpness, &laptop), None);
        // Neither: the curve; a value that cannot move is no control.
        let plain = Can {
            brightness: Some((50, 50, 50)),
            ..Can::default()
        };
        assert_eq!(control(Test::BlackLevel, &plain), Some(Control::Black));
        assert_eq!(control(Test::Gamma, &plain), Some(Control::Gamma));
        assert_eq!(control(Test::Banding, &plain), None);
    }

    #[test]
    fn values_move_within_their_ranges_and_warmth_moves_red_against_blue() {
        let can = Can {
            brightness: ddc(50),
            ..Can::default()
        };
        let start = Values::of(&can, ColorAdjust::default());
        assert_eq!(start.get(Control::Brightness), 50.0);
        assert_eq!(start.warmth, 0.0);
        let mut v = start;
        v.set(Control::Brightness, 62.0);
        v.set(Control::Gamma, 3.0);
        v.set(Control::Black, -40.0);
        v.set(Control::Warmth, 100.0);
        assert_eq!(v.brightness, Some(62));
        assert_eq!(v.colour.gamma, 1.4);
        assert_eq!(v.colour.black, -0.15);
        assert!((v.colour.red - 1.15).abs() < 1e-6 && (v.colour.blue - 0.85).abs() < 1e-6);
        // Read back from the curve it made.
        assert!((Values::of(&can, v.colour).warmth - 1.0).abs() < 1e-6);
        assert_eq!(range(Control::Brightness, &can), (0.0, 100.0, 1.0));
    }

    #[test]
    fn what_changed_is_said_in_plain_numbers_once_each() {
        let can = Can {
            brightness: ddc(50),
            ..Can::default()
        };
        let start = Values::of(&can, ColorAdjust::default());
        let mut now = start;
        now.set(Control::Brightness, 62.0);
        now.set(Control::Gamma, 1.1);
        let controls = [
            Control::Brightness,
            Control::Gamma,
            Control::Warmth,
            Control::Brightness,
        ];
        assert_eq!(
            changes(&start, &now, &controls),
            [
                Change {
                    control: Control::Brightness,
                    before: "50".into(),
                    after: "62".into()
                },
                Change {
                    control: Control::Gamma,
                    before: "1.00".into(),
                    after: "1.10".into()
                },
            ]
        );
        assert_eq!(shown(Control::Black, 5.0), "+5");
        assert_eq!(shown(Control::Warmth, 0.2), "0");
        assert_eq!(shown(Control::HdrPeak, 600.0), "600");
        assert_eq!(unit(Control::HdrPeak), Unit::Nits);
    }

    #[test]
    fn what_is_read_back_says_whether_it_took() {
        let put = ColorAdjust {
            gamma: 1.2,
            ..ColorAdjust::default()
        }
        .ramp();
        // A driver keeping 10 bits.
        let mut read = put;
        for ch in &mut read {
            for v in ch.iter_mut() {
                *v &= !0x3F;
            }
        }
        assert!(same_ramp(&put, &read));
        assert!(!same_ramp(&put, &ColorAdjust::default().ramp()));
        assert_eq!(check_level(62, Some(62)), Checked::Took);
        assert_eq!(check_level(62, Some(50)), Checked::Reports(50));
        assert_eq!(check_level(62, None), Checked::Silent);
    }
}
