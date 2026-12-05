//! What the guided calibration came to, per screen: the screen's name, the
//! day, and its settings before and after, so the two can be compared with
//! one press on the Display page.

use crate::display_control::ColorAdjust;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A screen's settings at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Setting {
    pub colour: ColorAdjust,
    /// The screen's own brightness and contrast (DDC/CI), when it answers.
    pub brightness: Option<u32>,
    pub contrast: Option<u32>,
}

/// One screen's last calibration.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Outcome {
    /// The name the screen gives itself.
    pub name: String,
    /// The day, `2026-01-31`.
    pub date: String,
    pub before: Setting,
    pub after: Setting,
}

/// By the monitor's device ID.
pub type Outcomes = BTreeMap<String, Outcome>;

/// Which of the two is on the screen now: `Some(true)` after, `Some(false)`
/// before, `None` when it is neither (changed by hand since) or when the
/// calibration changed nothing.
pub fn showing(o: &Outcome, now: &Setting) -> Option<bool> {
    if same(&o.after, &o.before) {
        return None;
    }
    if same(&o.after, now) {
        Some(true)
    } else if same(&o.before, now) {
        Some(false)
    } else {
        None
    }
}

/// The same to the eye: sliders move in small steps, and a screen that
/// stopped answering DDC/CI is not a difference.
fn same(a: &Setting, b: &Setting) -> bool {
    let near = |x: f32, y: f32| (x - y).abs() < 0.004;
    let level = |x: Option<u32>, y: Option<u32>| match (x, y) {
        (Some(x), Some(y)) => x == y,
        _ => true,
    };
    near(a.colour.red, b.colour.red)
        && near(a.colour.green, b.colour.green)
        && near(a.colour.blue, b.colour.blue)
        && near(a.colour.gamma, b.colour.gamma)
        && near(a.colour.black, b.colour.black)
        && level(a.brightness, b.brightness)
        && level(a.contrast, b.contrast)
}

fn file() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join("screen-results.json"))
}

pub fn load() -> Outcomes {
    file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save(all: &Outcomes) {
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, serde_json::to_vec_pretty(all).unwrap_or_default());
    }
}

/// Forgets every outcome (the reset of everything).
pub fn forget_all() {
    if let Some(f) = file() {
        let _ = std::fs::remove_file(f);
    }
}

/// Today, as outcomes keep it.
pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(gamma: f32, brightness: Option<u32>) -> Setting {
        Setting {
            colour: ColorAdjust {
                gamma,
                ..ColorAdjust::default()
            },
            brightness,
            contrast: Some(50),
        }
    }

    #[test]
    fn the_page_knows_which_of_the_two_is_on_the_screen() {
        let o = Outcome {
            name: "Screen".into(),
            date: "2026-12-05".into(),
            before: setting(1.0, Some(80)),
            after: setting(1.1, Some(60)),
        };
        assert_eq!(showing(&o, &setting(1.1, Some(60))), Some(true));
        assert_eq!(showing(&o, &setting(1.0, Some(80))), Some(false));
        // Moved by hand since: neither.
        assert_eq!(showing(&o, &setting(1.05, Some(60))), None);
        assert_eq!(showing(&o, &setting(1.1, Some(70))), None);
        // A slider's rounding is not a difference, nor a screen gone quiet.
        assert_eq!(showing(&o, &setting(1.1009, None)), Some(true));
    }

    #[test]
    fn a_calibration_that_changed_nothing_has_nothing_to_compare() {
        let o = Outcome {
            before: setting(1.0, Some(80)),
            after: setting(1.0, Some(80)),
            ..Outcome::default()
        };
        assert_eq!(showing(&o, &setting(1.0, Some(80))), None);
    }

    #[test]
    fn outcomes_are_kept_by_screen_and_read_back() {
        let mut all = Outcomes::new();
        all.insert(
            r"MONITOR\ABC\{1}\0001".into(),
            Outcome {
                name: "Left".into(),
                date: "2026-12-05".into(),
                before: setting(1.0, None),
                after: setting(0.9, Some(40)),
            },
        );
        let text = serde_json::to_string(&all).unwrap();
        let back: Outcomes = serde_json::from_str(&text).unwrap();
        assert_eq!(back, all);
        // A file from before a field existed still reads.
        let old: Outcomes = serde_json::from_str(r#"{"x":{"name":"Old"}}"#).unwrap();
        assert_eq!(old["x"].name, "Old");
        assert_eq!(old["x"].after, Setting::default());
    }
}
