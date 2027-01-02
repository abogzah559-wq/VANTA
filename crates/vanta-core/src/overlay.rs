//! The performance overlay (`04` S5): what the user chose for it. The
//! plate, its readings and its window are the app's (`home::overlay`);
//! this part is plain data, tested anywhere.
//!
//! A settings file from 0.1.0 has no `overlay` section: its own overlay
//! choices (the metrics in their order, the corner, the shape and the
//! columns, the scale, the screen, when it shows and whether captures
//! leave it out) become this section once, when the file is read
//! ([`Overlay::from_old`]).

use serde::{Deserialize, Serialize};

use crate::bar_look::{Glass, Rgb};

/// The plate's templates (`04` S5.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Template {
    /// Fused to the screen's edge: a flat side on the edge, the other
    /// corners round, curving into the edge at both shoulders.
    #[default]
    Notch,
    /// A pill a little away from the edge.
    Island,
    /// A strip the screen's whole width.
    Bar,
    /// A card in a corner, its readings in two columns.
    Corner,
    /// The frame rate alone.
    Minimal,
    /// One reading a row.
    Vertical,
}

impl Template {
    pub const ALL: [Template; 6] = [
        Template::Notch,
        Template::Island,
        Template::Bar,
        Template::Corner,
        Template::Minimal,
        Template::Vertical,
    ];

    /// The places it may be at: a notch and a bar lie along the top or the
    /// bottom edge, a corner card in a corner, the rest anywhere.
    pub fn places(self) -> &'static [Place] {
        match self {
            Template::Notch | Template::Bar => &[Place::Top, Place::Bottom],
            Template::Corner => &[
                Place::TopLeft,
                Place::TopRight,
                Place::BottomLeft,
                Place::BottomRight,
            ],
            Template::Island | Template::Minimal | Template::Vertical => &Place::ALL,
        }
    }

    /// `place` if it may be there, else the nearest place it may be at
    /// (the same edge first: top stays top).
    pub fn fit(self, place: Place) -> Place {
        let places = self.places();
        if places.contains(&place) {
            return place;
        }
        let (x, y) = place.at();
        places
            .iter()
            .copied()
            .min_by_key(|p| {
                let (px, py) = p.at();
                // The same edge (top or bottom) weighs more than the side.
                (py - y).abs() * 3 + (px - x).abs()
            })
            .unwrap_or(Place::Top)
    }
}

/// Where on its screen the plate is: a corner or the middle of an edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    TopLeft,
    #[default]
    Top,
    TopRight,
    Left,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Place {
    pub const ALL: [Place; 8] = [
        Place::TopLeft,
        Place::Top,
        Place::TopRight,
        Place::Left,
        Place::Right,
        Place::BottomLeft,
        Place::Bottom,
        Place::BottomRight,
    ];

    /// Its column and row: -1 the start (left, top), 0 the middle, 1 the
    /// end.
    pub fn at(self) -> (i32, i32) {
        match self {
            Place::TopLeft => (-1, -1),
            Place::Top => (0, -1),
            Place::TopRight => (1, -1),
            Place::Left => (-1, 0),
            Place::Right => (1, 0),
            Place::BottomLeft => (-1, 1),
            Place::Bottom => (0, 1),
            Place::BottomRight => (1, 1),
        }
    }

    /// 0.1.0's corner names; its free position is not kept (a position in
    /// pixels on one screen), so it starts at the top.
    pub fn from_anchor(anchor: &str) -> Place {
        match anchor {
            "top-left" => Place::TopLeft,
            "top-right" => Place::TopRight,
            "bottom-left" => Place::BottomLeft,
            "bottom-right" => Place::BottomRight,
            _ => Place::Top,
        }
    }
}

/// A reading the plate can show (`04` S5.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    /// The game's frames a second.
    Fps,
    /// The rate its slowest 1 % of frames ran at.
    Low,
    /// The time between its frames.
    FrameTime,
    /// Its frame times over the last minute.
    FrameGraph,
    /// The processor's share busy.
    Cpu,
    CpuTemp,
    CpuPower,
    /// The graphics card's share busy.
    Gpu,
    GpuTemp,
    GpuPower,
    /// The graphics card's memory in use.
    Vram,
    /// The memory in use, as a share.
    Ram,
    /// Down and up.
    Network,
    /// The battery's charge.
    Battery,
    /// The time.
    Clock,
}

impl Metric {
    pub const ALL: [Metric; 15] = [
        Metric::Fps,
        Metric::Low,
        Metric::FrameTime,
        Metric::FrameGraph,
        Metric::Cpu,
        Metric::CpuTemp,
        Metric::CpuPower,
        Metric::Gpu,
        Metric::GpuTemp,
        Metric::GpuPower,
        Metric::Vram,
        Metric::Ram,
        Metric::Network,
        Metric::Battery,
        Metric::Clock,
    ];

    /// The game's frames: these need the frame-rate service.
    pub fn of_frames(self) -> bool {
        matches!(
            self,
            Metric::Fps | Metric::Low | Metric::FrameTime | Metric::FrameGraph
        )
    }

    /// 0.1.0's metric keys; those the plan's list leaves out (clocks,
    /// fans, ping, disks) have none.
    pub fn from_old(key: &str) -> Option<Metric> {
        Some(match key {
            "fps" => Metric::Fps,
            "fps_low" => Metric::Low,
            "frame_time" => Metric::FrameTime,
            "frame_graph" => Metric::FrameGraph,
            "cpu_load" => Metric::Cpu,
            "cpu_temp" => Metric::CpuTemp,
            "cpu_power" => Metric::CpuPower,
            "gpu_load" => Metric::Gpu,
            "gpu_temp" => Metric::GpuTemp,
            "gpu_power" => Metric::GpuPower,
            "gpu_vram_used" | "gpu_vram_pct" => Metric::Vram,
            "ram_used" | "ram_pct" => Metric::Ram,
            "net_up" | "net_down" => Metric::Network,
            "battery_pct" => Metric::Battery,
            _ => return None,
        })
    }
}

/// How the overlay behaves over one game (`04` S5.6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Compat {
    /// Shown over the game.
    #[default]
    Topmost,
    /// Hidden while the game holds the pointer; the overlay's shortcut
    /// shows it a few seconds.
    LowImpact,
    /// Not shown over this game.
    Off,
}

/// One game's [`Compat`], by its program's file name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameRule {
    /// The file name, lower case ("game.exe").
    pub exe: String,
    pub compat: Compat,
    /// The self-test chose it; the user's own choice is never replaced by
    /// one.
    #[serde(default)]
    pub learned: bool,
}

/// What the user chose for the overlay (see the module). Whether it is on
/// is `Settings::overlay_enabled` (0.1.0's, kept by the game profiles),
/// its shortcut `Settings::shortcuts.overlay`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    /// 0 for a file that had no section (see the module); 1 since.
    pub version: u8,
    pub template: Template,
    pub place: Place,
    /// Moved from its place this far, DIPs (right and down).
    pub offset: [i16; 2],
    /// Its size, percent: 75 to 150.
    pub scale: u8,
    /// The screen it is on, by its device path (`\\?\DISPLAY#…`); empty: the
    /// main one.
    pub screen: String,
    /// As it was said until 0.3.0: 0 the main one, otherwise the n-th from
    /// the left. It counts until that screen's path is known, then it is 0.
    pub monitor: u8,
    /// The readings, in order.
    pub metrics: Vec<Metric>,
    /// A reading's own colour; the others the plate's text colour.
    pub colours: Vec<(Metric, Rgb)>,
    /// Readings past the alerts' thresholds take the warning colours.
    pub warnings: bool,
    /// The plate: solid black or one of the glass looks.
    pub material: Glass,
    /// Shown only while a game is in front.
    pub in_games_only: bool,
    /// Left out of screenshots, recordings and streams.
    pub hidden_from_capture: bool,
    /// Each game's behaviour.
    pub games: Vec<GameRule>,
}

/// 0.1.0's default readings.
const DEFAULT_METRICS: [Metric; 6] = [
    Metric::Fps,
    Metric::Cpu,
    Metric::CpuTemp,
    Metric::Gpu,
    Metric::GpuTemp,
    Metric::Ram,
];

pub const SCALE_MIN: u8 = 75;
pub const SCALE_MAX: u8 = 150;

impl Default for Overlay {
    fn default() -> Self {
        Self {
            version: 1,
            template: Template::default(),
            place: Place::default(),
            offset: [0, 0],
            scale: 100,
            screen: String::new(),
            monitor: 0,
            metrics: DEFAULT_METRICS.to_vec(),
            colours: Vec::new(),
            warnings: false,
            material: Glass::Solid,
            in_games_only: false,
            hidden_from_capture: true,
            games: Vec::new(),
        }
    }
}

/// 0.1.0's overlay choices, as its settings file holds them.
pub struct Old<'a> {
    pub metrics: &'a [String],
    pub anchor: &'a str,
    pub shape: &'a str,
    pub columns: u8,
    pub scale: f64,
    pub monitor: u8,
    pub show_when: &'a str,
    pub hide_from_capture: bool,
}

impl Overlay {
    /// The section of a file that had none (see the module).
    pub fn unset() -> Self {
        Self {
            version: 0,
            ..Self::default()
        }
    }

    /// The section made from 0.1.0's choices.
    pub fn from_old(old: &Old) -> Self {
        let mut metrics = Vec::new();
        for m in old.metrics.iter().filter_map(|k| Metric::from_old(k)) {
            if !metrics.contains(&m) {
                metrics.push(m);
            }
        }
        // One row, one a row, or a grid (0.1.0's columns).
        let template = match old.columns {
            1 => Template::Vertical,
            2.. => Template::Corner,
            0 => match old.shape {
                "notch" => Template::Notch,
                _ => Template::Island,
            },
        };
        Self {
            template,
            place: template.fit(Place::from_anchor(old.anchor)),
            scale: scale_percent(old.scale),
            monitor: old.monitor,
            metrics,
            in_games_only: old.show_when == "fullscreen",
            hidden_from_capture: old.hide_from_capture,
            ..Self::default()
        }
    }

    /// Its readings as the template shows them: the frame rate alone for
    /// Minimal.
    pub fn shown(&self) -> Vec<Metric> {
        match self.template {
            Template::Minimal => vec![Metric::Fps],
            _ => self.metrics.clone(),
        }
    }

    /// The place the template is at (a place it may not be at moves to the
    /// nearest it may).
    pub fn placed(&self) -> Place {
        self.template.fit(self.place)
    }

    /// The scale as a factor, within its bounds.
    pub fn factor(&self) -> f32 {
        f32::from(self.scale.clamp(SCALE_MIN, SCALE_MAX)) / 100.0
    }

    pub fn colour(&self, metric: Metric) -> Option<Rgb> {
        self.colours
            .iter()
            .find(|(m, _)| *m == metric)
            .map(|(_, c)| *c)
    }

    /// The behaviour over the game whose program is `exe` (a path or a
    /// file name).
    pub fn compat(&self, exe: &str) -> Compat {
        let name = file_name(exe);
        self.games
            .iter()
            .find(|g| g.exe == name)
            .map_or(Compat::Topmost, |g| g.compat)
    }

    /// Sets `metric`'s own colour; none gives it the plate's.
    pub fn set_colour(&mut self, metric: Metric, colour: Option<Rgb>) {
        self.colours.retain(|(m, _)| *m != metric);
        self.colours.extend(colour.map(|c| (metric, c)));
    }

    /// The user chose `compat` for the game `exe`. The default is kept
    /// too: the self-test does not put its own in its place.
    pub fn set_compat(&mut self, exe: &str, compat: Compat) {
        let name = file_name(exe);
        let rule = GameRule {
            exe: name,
            compat,
            learned: false,
        };
        match self.games.iter_mut().find(|g| g.exe == rule.exe) {
            Some(g) => *g = rule,
            None => self.games.push(rule),
        }
    }

    /// The game `exe` has no rule of its own any more.
    pub fn forget(&mut self, exe: &str) {
        let name = file_name(exe);
        self.games.retain(|g| g.exe != name);
    }

    /// The self-test found `compat` right for `exe`: kept unless the user
    /// chose one for it. True when it changed.
    pub fn learn(&mut self, exe: &str, compat: Compat) -> bool {
        let name = file_name(exe);
        match self.games.iter_mut().find(|g| g.exe == name) {
            Some(g) if !g.learned => false,
            Some(g) => {
                let changed = g.compat != compat;
                g.compat = compat;
                changed
            }
            None if compat == Compat::Topmost => false,
            None => {
                self.games.push(GameRule {
                    exe: name,
                    compat,
                    learned: true,
                });
                true
            }
        }
    }
}

/// 0.1.0's scale factor as a percent within the plan's bounds.
fn scale_percent(scale: f64) -> u8 {
    if !scale.is_finite() {
        return 100;
    }
    (scale * 100.0)
        .round()
        .clamp(f64::from(SCALE_MIN), f64::from(SCALE_MAX)) as u8
}

/// A program's file name, lower case.
fn file_name(exe: &str) -> String {
    exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old<'a>(metrics: &'a [String], anchor: &'a str, shape: &'a str, columns: u8) -> Old<'a> {
        Old {
            metrics,
            anchor,
            shape,
            columns,
            scale: 1.0,
            monitor: 0,
            show_when: "always",
            hide_from_capture: true,
        }
    }

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_defaults_are_0_1_0s() {
        let o = Overlay::default();
        assert_eq!(o.template, Template::Notch);
        assert_eq!(o.place, Place::Top);
        assert_eq!(o.material, Glass::Solid);
        assert!(!o.warnings, "warning colours are off by default");
        assert!(o.hidden_from_capture);
        assert_eq!(o.metrics[0], Metric::Fps);
        assert_eq!(o.version, 1);
        assert_eq!(Overlay::unset().version, 0);
    }

    #[test]
    fn choices_from_0_1_0_carry_over() {
        let m = keys(&[
            "gpu_temp",
            "fps",
            "gpu_core_clock",
            "ram_used",
            "ram_pct",
            "net_up",
        ]);
        let o = Overlay::from_old(&Old {
            scale: 1.6,
            monitor: 2,
            show_when: "fullscreen",
            hide_from_capture: false,
            ..old(&m, "bottom-right", "notch", 0)
        });
        // Order kept, the clock dropped, the two memory keys one reading.
        assert_eq!(
            o.metrics,
            vec![Metric::GpuTemp, Metric::Fps, Metric::Ram, Metric::Network]
        );
        // A notch lies along an edge: the bottom-right corner is the bottom.
        assert_eq!((o.template, o.place), (Template::Notch, Place::Bottom));
        assert_eq!(o.scale, SCALE_MAX);
        assert_eq!(o.monitor, 2);
        assert!(o.in_games_only);
        assert!(!o.hidden_from_capture);
        assert_eq!(o.version, 1);
    }

    #[test]
    fn columns_from_0_1_0_choose_the_template() {
        let m = keys(&["fps"]);
        assert_eq!(
            Overlay::from_old(&old(&m, "top-left", "pill", 1)).template,
            Template::Vertical
        );
        let grid = Overlay::from_old(&old(&m, "top-center", "pill", 3));
        assert_eq!(grid.template, Template::Corner);
        assert_eq!(
            grid.place,
            Place::TopLeft,
            "a corner card goes to the nearest corner"
        );
        assert_eq!(
            Overlay::from_old(&old(&m, "free", "rounded", 0)).template,
            Template::Island
        );
    }

    #[test]
    fn every_place_fits_every_template() {
        for t in Template::ALL {
            for p in Place::ALL {
                let fit = t.fit(p);
                assert!(t.places().contains(&fit), "{t:?} at {p:?}");
                if t.places().contains(&p) {
                    assert_eq!(fit, p);
                }
                // Top stays top, bottom bottom.
                if p.at().1 != 0 {
                    assert_eq!(fit.at().1, p.at().1, "{t:?} at {p:?} went to {fit:?}");
                }
            }
        }
    }

    #[test]
    fn minimal_shows_the_frame_rate_alone() {
        let o = Overlay {
            template: Template::Minimal,
            ..Overlay::default()
        };
        assert_eq!(o.shown(), vec![Metric::Fps]);
    }

    #[test]
    fn the_users_choice_for_a_game_outranks_the_self_test() {
        let mut o = Overlay::default();
        assert_eq!(o.compat(r"C:\Games\Game.exe"), Compat::Topmost);
        assert!(o.learn(r"C:\Games\Game.exe", Compat::LowImpact));
        assert_eq!(o.compat("game.exe"), Compat::LowImpact);
        assert!(!o.learn("GAME.EXE", Compat::LowImpact), "nothing changed");
        o.set_compat("game.exe", Compat::Off);
        assert!(
            !o.learn("game.exe", Compat::Topmost),
            "the user's choice stays"
        );
        assert_eq!(o.compat("game.exe"), Compat::Off);
        o.set_compat("game.exe", Compat::Topmost);
        assert!(
            !o.learn("game.exe", Compat::LowImpact),
            "the default too, once the user chose it"
        );
        assert_eq!(o.compat("game.exe"), Compat::Topmost);
        o.forget("Game.exe");
        assert!(o.games.is_empty());
        assert!(!o.learn("other.exe", Compat::Topmost));
        assert!(o.games.is_empty());
    }

    #[test]
    fn a_reading_has_one_colour_or_the_plates() {
        let mut o = Overlay::default();
        o.set_colour(Metric::Fps, Some([1, 2, 3]));
        o.set_colour(Metric::Cpu, Some([4, 5, 6]));
        o.set_colour(Metric::Fps, Some([7, 8, 9]));
        assert_eq!(o.colour(Metric::Fps), Some([7, 8, 9]));
        assert_eq!(o.colours.len(), 2);
        o.set_colour(Metric::Fps, None);
        assert_eq!(o.colour(Metric::Fps), None);
        assert_eq!(o.colour(Metric::Cpu), Some([4, 5, 6]));
    }

    #[test]
    fn the_scale_stays_within_bounds() {
        assert_eq!(scale_percent(0.5), SCALE_MIN);
        assert_eq!(scale_percent(1.234), 123);
        assert_eq!(scale_percent(f64::NAN), 100);
        let o = Overlay {
            scale: 200,
            ..Overlay::default()
        };
        assert!((o.factor() - 1.5).abs() < f32::EPSILON);
    }

    #[test]
    fn it_round_trips() {
        let o = Overlay {
            colours: vec![(Metric::Fps, [255, 0, 0])],
            games: vec![GameRule {
                exe: "a.exe".into(),
                compat: Compat::LowImpact,
                learned: true,
            }],
            ..Overlay::default()
        };
        let json = serde_json::to_string(&o).unwrap();
        assert!(json.contains("\"low-impact\""), "{json}");
        assert_eq!(serde_json::from_str::<Overlay>(&json).unwrap(), o);
        // A section missing fields takes their defaults.
        let partial: Overlay = serde_json::from_str(r#"{"template":"bar"}"#).unwrap();
        assert_eq!(partial.template, Template::Bar);
        assert_eq!(partial.scale, 100);
    }
}
