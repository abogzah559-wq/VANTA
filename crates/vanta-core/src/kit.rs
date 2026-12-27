//! Kits (`04` S7): one choice that sets how VANTA's surfaces on the
//! desktop look together: the bar's parts and layout, the clock, the
//! weather, the theme behind the island, the overlay's template, VANTA's
//! accent and the look of the apps' icons. VANTA has ten ([`builtin`]);
//! more come from `.vantakit` files ([`from_file`]). Plain data: the app
//! puts one on and follows it.
//!
//! A kit changes how things look, never whether they show or where
//! ([`Kit::put_on`]): the clock's and the weather's switches, the clock's
//! place, the weather's place and unit, the calendar, the digits, and the
//! bar's sizes, names, hiding and floating stay as the user set them.

use serde::{Deserialize, Serialize};

use crate::bar_look::{self, Back, BarLook, Plate, Rgb};
use crate::clock::{BarSide, Clock, DateForm, Face, Font, Hours, Weight};
use crate::overlay::Template;
use crate::settings::Settings;
use crate::weather::Weather;

/// The look of the apps' icons that goes with a kit (`07` P1.6's looks).
/// Putting a kit on leaves the icons as they are: they are the shortcuts'
/// of the whole PC, some only an administrator may change, and the Apps
/// page puts a look on them when asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Icons {
    #[default]
    Original,
    Dark,
    Light,
    Clear,
    Smoked,
    Tinted {
        hue: f32,
        strength: f32,
    },
    Auto,
}

/// A kit (see the module).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kit {
    /// A built-in's name in lowercase; a file's name, as the app keeps it.
    #[serde(skip)]
    pub id: String,
    /// Its name and one line about it (a built-in's in English: the app
    /// shows them in its language).
    pub name: String,
    pub about: String,
    /// The bar's parts; the user's sizes and behaviour are kept
    /// ([`bar_look::keeping`]).
    pub bar: BarLook,
    /// The bar's layout preset: "windows", "centred" or "split".
    pub layout: String,
    /// The clock's look and the weather's.
    pub clock: Clock,
    pub weather: Weather,
    /// The theme behind the island (`04` S6), by its id.
    pub theme: Option<String>,
    /// The overlay's template (`04` S5).
    pub template: Template,
    /// VANTA's accent; none: its own violet.
    pub accent: Option<Rgb>,
    pub icons: Icons,
}

impl Default for Kit {
    fn default() -> Self {
        Kit {
            id: String::new(),
            name: String::new(),
            about: String::new(),
            bar: BarLook::default(),
            layout: LAYOUTS[0].to_owned(),
            clock: Clock::default(),
            weather: Weather::default(),
            theme: None,
            template: Template::default(),
            accent: None,
            icons: Icons::Original,
        }
    }
}

/// The layout presets a kit may name (`04` S1.7's, but the custom one).
pub const LAYOUTS: [&str; 3] = ["windows", "centred", "split"];

/// The `.vantakit` format this version writes; 0.1.0 wrote 1.
pub const FORMAT: u32 = 2;
/// The largest file read, bytes (0.1.0's).
pub const MOST_BYTES: u64 = 64 * 1024;
/// A name's and an about line's longest, in characters (0.1.0's).
pub const NAME_MOST: usize = 28;
pub const ABOUT_MOST: usize = 80;
/// How many kits from files are kept (0.1.0's own kits).
pub const MINE_MOST: usize = 6;

/// What a kit sets in the settings: what is put back to take it off.
#[derive(Clone, Debug, PartialEq)]
pub struct Worn {
    pub bar_look: BarLook,
    pub bar_layout: String,
    pub clock: Clock,
    pub weather: Weather,
    pub theme: Option<String>,
    pub template: Template,
    pub accent: Option<Rgb>,
    /// The accent was the wallpaper's: a kit's own takes its place.
    pub accent_from_wallpaper: bool,
}

impl Worn {
    /// What `s` has of what a kit sets.
    pub fn of(s: &Settings) -> Self {
        Worn {
            bar_look: s.bar_look.clone(),
            bar_layout: s.bar_layout.clone(),
            clock: s.clock.clone(),
            weather: s.weather.clone(),
            theme: s.themes.current.clone(),
            template: s.overlay.template,
            accent: s.accent,
            accent_from_wallpaper: s.accent_from_wallpaper,
        }
    }

    /// Puts it back into `s`.
    pub fn put_back(&self, s: &mut Settings) {
        s.bar_look = self.bar_look.clone();
        s.bar_layout = self.bar_layout.clone();
        s.clock = self.clock.clone();
        s.weather = self.weather.clone();
        s.themes.current = self.theme.clone();
        s.overlay.template = self.template;
        s.accent = self.accent;
        s.accent_from_wallpaper = self.accent_from_wallpaper;
    }
}

impl Kit {
    /// `s` with this kit on (see the module for what stays).
    pub fn put_on(&self, s: &Settings) -> Settings {
        let mut s = s.clone();
        s.bar_look = bar_look::keeping(&self.bar, &s.bar_look).clamped();
        s.bar_layout = layout(&self.layout).to_owned();
        let user = &s.clock;
        s.clock = Clock {
            on: user.on,
            place: user.place,
            corner: user.corner,
            free: user.free,
            calendar: user.calendar,
            digits: user.digits,
            pattern: if self.clock.date == DateForm::Custom {
                self.clock.pattern.clone()
            } else {
                user.pattern.clone()
            },
            ..self.clock.clone()
        }
        .clamped();
        let user = &s.weather;
        s.weather = Weather {
            on: user.on,
            place: user.place.clone(),
            unit: user.unit,
            ..self.weather.clone()
        }
        .clamped();
        s.themes.current.clone_from(&self.theme);
        s.overlay.template = self.template;
        s.accent = self.accent;
        s.accent_from_wallpaper = false;
        s
    }

    /// Whether `s` has this kit on.
    pub fn worn(&self, s: &Settings) -> bool {
        Worn::of(&self.put_on(s)) == Worn::of(s)
    }

    /// What is on in `s`, as a kit named `name` (a custom layout as
    /// Windows': a kit holds a preset).
    pub fn of(s: &Settings, name: &str, about: &str) -> Kit {
        Kit {
            id: String::new(),
            name: cut(name, NAME_MOST),
            about: cut(about, ABOUT_MOST),
            bar: s.bar_look.clone(),
            layout: layout(&s.bar_layout).to_owned(),
            clock: s.clock.clone(),
            weather: nowhere(s.weather.clone()),
            theme: s.themes.current.clone(),
            template: s.overlay.template,
            accent: s.accent_now(),
            icons: Icons::Original,
        }
    }
}

/// The weather's look without where the person lives: a kit is made to be
/// given away.
fn nowhere(weather: Weather) -> Weather {
    Weather {
        place: None,
        ..weather
    }
}

/// `name` if it is a kit's layout, else Windows'.
fn layout(name: &str) -> &'static str {
    LAYOUTS
        .into_iter()
        .find(|l| *l == name)
        .unwrap_or(LAYOUTS[0])
}

/// `text` trimmed, at most `most` characters.
fn cut(text: &str, most: usize) -> String {
    text.trim()
        .chars()
        .take(most)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// A bar theme of S1.8 by id, over Windows' sizes.
fn bar(id: &str) -> BarLook {
    bar_look::theme(id, &BarLook::default()).unwrap_or_default()
}

/// The ten kits, in `04`'s order (`_dev/decisions.md` S7 kits: each is the
/// bar theme, the island theme and 0.1.0's kit of its name where there
/// is one).
pub fn builtin() -> Vec<Kit> {
    let kit = |name: &str, about: &str| Kit {
        id: name.to_lowercase(),
        name: name.to_owned(),
        about: about.to_owned(),
        ..Kit::default()
    };
    // 0.1.0's Modern and Mono faces.
    let modern = Font::Installed("Segoe UI Variable Display".to_owned());
    let mono = Font::Installed("Cascadia Mono".to_owned());
    let green = [108, 229, 168];
    vec![
        Kit {
            bar: bar("windows"),
            ..kit("Windows", "Everything as Windows comes")
        },
        Kit {
            bar: bar("midnight"),
            icons: Icons::Dark,
            ..kit("Obsidian", "Deep and dark, a violet accent")
        },
        Kit {
            bar: bar("clear"),
            clock: Clock {
                face: Face::Thin,
                font: modern.clone(),
                ..Clock::default()
            },
            weather: Weather {
                font: modern,
                ..Weather::default()
            },
            icons: Icons::Clear,
            ..kit("Clear", "Nothing but your desktop behind")
        },
        Kit {
            bar: bar("frosted"),
            clock: Clock {
                face: Face::Line,
                accent: Some([96, 205, 255]),
                date: DateForm::Short,
                ..Clock::default()
            },
            accent: Some([0x1F, 0xA6, 0xBF]),
            icons: Icons::Smoked,
            ..kit("Frost", "Frosted glass, a light blue line by the time")
        },
        Kit {
            bar: bar("liquid"),
            ..kit("Liquid", "Liquid glass along the bar")
        },
        Kit {
            bar: bar("satin"),
            ..kit("Satin", "Satin glass along the bar")
        },
        Kit {
            bar: bar("smoked"),
            icons: Icons::Smoked,
            ..kit("Smoke", "Smoked glass along the bar")
        },
        Kit {
            theme: Some("ember".to_owned()),
            accent: Some([0xC7, 0x7F, 0x12]),
            ..kit("Ember", "Embers behind the island, an amber accent")
        },
        Kit {
            theme: Some("cobalt".to_owned()),
            ..kit("Cobalt", "Cobalt blue behind the island")
        },
        Kit {
            bar: BarLook {
                back: Back::Colour,
                back_colour: [10, 14, 12],
                back_strength: Some(92),
                line: false,
                plate: Plate::Outline,
                plate_border: 1,
                plate_radius: 2,
                plate_opacity: 55,
                plate_colour: Some(green),
                mark_colour: Some(green),
                ..BarLook::default()
            },
            clock: Clock {
                face: Face::Large,
                font: mono.clone(),
                weight: Weight::Regular,
                hours: Hours::H24,
                date: DateForm::Numbers,
                time_colour: Some(green),
                date_colour: Some(green),
                bar: BarSide::Hidden,
                ..Clock::default()
            },
            weather: Weather {
                font: mono,
                weight: Weight::Regular,
                ..Weather::default()
            },
            accent: Some([0x2E, 0x9E, 0x62]),
            icons: Icons::Tinted {
                hue: 0.41,
                strength: 0.85,
            },
            ..kit("Terminal", "Green on black, fixed-width figures")
        },
    ]
}

/// A `.vantakit` file.
#[derive(Serialize, Deserialize)]
struct File {
    vanta_kit: u32,
    kit: Kit,
}

/// `kit` as a `.vantakit` file's text.
pub fn to_file(kit: &Kit) -> String {
    let file = File {
        vanta_kit: FORMAT,
        kit: Kit {
            weather: nowhere(kit.weather.clone()),
            ..kit.clone()
        },
    };
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// Why a file is not taken as a kit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Larger than [`MOST_BYTES`].
    TooBig,
    /// Not a kit at all.
    NotAKit,
    /// VANTA 0.1.0's: its looks were Explorer's.
    Older,
    /// From a newer VANTA.
    Newer,
}

/// The kit in a `.vantakit` file's `text`: its name and about line cut to
/// their longest, its layout one a kit may have, its looks within their
/// ranges.
pub fn from_file(text: &str) -> Result<Kit, Refused> {
    if text.len() as u64 > MOST_BYTES {
        return Err(Refused::TooBig);
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| Refused::NotAKit)?;
    let format = value
        .get("vanta_kit")
        .and_then(serde_json::Value::as_u64)
        .ok_or(Refused::NotAKit)?;
    match format {
        0 => return Err(Refused::NotAKit),
        1 => return Err(Refused::Older),
        f if f > u64::from(FORMAT) => return Err(Refused::Newer),
        _ => {}
    }
    let file: File = serde_json::from_value(value).map_err(|_| Refused::NotAKit)?;
    let k = file.kit;
    if k.name.trim().is_empty() {
        return Err(Refused::NotAKit);
    }
    Ok(Kit {
        id: String::new(),
        name: cut(&k.name, NAME_MOST),
        about: cut(&k.about, ABOUT_MOST),
        bar: k.bar.clamped(),
        layout: layout(&k.layout).to_owned(),
        clock: k.clock.clamped(),
        weather: nowhere(k.weather.clamped()),
        ..k
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{Corner, Place};
    use crate::weather::Unit;

    #[test]
    fn there_are_the_ten_of_the_plan_in_its_order() {
        let names: Vec<String> = builtin().into_iter().map(|k| k.name).collect();
        assert_eq!(
            names,
            [
                "Windows", "Obsidian", "Clear", "Frost", "Liquid", "Satin", "Smoke", "Ember",
                "Cobalt", "Terminal"
            ]
        );
        let ids: Vec<String> = builtin().into_iter().map(|k| k.id).collect();
        assert_eq!(ids[1], "obsidian");
        // No two look the same.
        let kits = builtin();
        let s = Settings::default();
        for (i, a) in kits.iter().enumerate() {
            for b in &kits[i + 1..] {
                assert_ne!(
                    Worn::of(&a.put_on(&s)),
                    Worn::of(&b.put_on(&s)),
                    "{} and {}",
                    a.name,
                    b.name
                );
            }
        }
    }

    #[test]
    fn a_kit_changes_the_look_and_keeps_what_belongs_to_this_pc() {
        let mut s = Settings::default();
        s.clock.on = false;
        s.clock.place = Place::Corner;
        s.clock.corner = Corner::Left;
        s.clock.digits = crate::clock::Digits::ArabicIndic;
        s.weather.on = true;
        s.weather.unit = Unit::Fahrenheit;
        s.bar_look.icon = 32;
        s.bar_look.hide = bar_look::Hide::Smart;
        s.bar_layout = "custom".to_owned();
        let terminal = builtin().pop().unwrap();
        let on = terminal.put_on(&s);
        assert!(!on.clock.on);
        assert_eq!(
            (on.clock.place, on.clock.corner),
            (Place::Corner, Corner::Left)
        );
        assert_eq!(on.clock.digits, crate::clock::Digits::ArabicIndic);
        assert_eq!(on.clock.hours, Hours::H24);
        assert!(on.weather.on);
        assert_eq!(on.weather.unit, Unit::Fahrenheit);
        assert_eq!(on.weather.font, terminal.weather.font);
        assert_eq!(
            (on.bar_look.icon, on.bar_look.hide),
            (32, bar_look::Hide::Smart)
        );
        assert_eq!(on.bar_look.back, Back::Colour);
        assert_eq!(on.bar_layout, "windows");
        assert_eq!(on.accent, Some([0x2E, 0x9E, 0x62]));
        assert!(terminal.worn(&on));
        assert!(!terminal.worn(&s));
        // What it changed goes back.
        let mut back = on;
        Worn::of(&s).put_back(&mut back);
        assert_eq!(back, s);
    }

    #[test]
    fn the_windows_kit_is_worn_by_new_settings() {
        let windows = &builtin()[0];
        assert!(windows.worn(&Settings::default()));
    }

    #[test]
    fn a_kit_travels_as_a_file() {
        let frost = builtin().swap_remove(3);
        let back = from_file(&to_file(&frost)).unwrap();
        assert_eq!(
            Kit {
                id: frost.id.clone(),
                ..back
            },
            frost
        );
    }

    /// A kit is made to be given away: it does not say where its maker is.
    #[test]
    fn a_kit_does_not_say_where_the_person_lives() {
        let mut s = Settings::default();
        s.weather.place = Some(crate::weather::Place {
            name: "Home".into(),
            region: String::new(),
            latitude: 12.5,
            longitude: 34.5,
            mine: true,
        });
        let mut kit = Kit::of(&s, "Mine", "");
        assert_eq!(kit.weather.place, None);
        // Putting it on leaves the weather where it is.
        assert_eq!(kit.put_on(&s).weather.place, s.weather.place);
        // One saved with it before.
        kit.weather.place.clone_from(&s.weather.place);
        let text = to_file(&kit);
        assert!(
            !text.contains("Home") && !text.contains("latitude"),
            "{text}"
        );
        let file = File {
            vanta_kit: FORMAT,
            kit,
        };
        let text = serde_json::to_string(&file).unwrap();
        assert!(text.contains("latitude"));
        assert_eq!(from_file(&text).unwrap().weather.place, None);
    }

    #[test]
    fn a_file_is_refused_when_it_is_no_kit_of_this_version() {
        assert_eq!(from_file("{}"), Err(Refused::NotAKit));
        assert_eq!(from_file("not json"), Err(Refused::NotAKit));
        assert_eq!(
            from_file(r#"{"vanta_kit":1,"kit":{"name":"Old"}}"#),
            Err(Refused::Older)
        );
        assert_eq!(
            from_file(r#"{"vanta_kit":3,"kit":{"name":"New"}}"#),
            Err(Refused::Newer)
        );
        assert_eq!(
            from_file(r#"{"vanta_kit":2,"kit":{"name":"  "}}"#),
            Err(Refused::NotAKit)
        );
        let big = format!(
            r#"{{"vanta_kit":2,"kit":{{"name":"{}"}}}}"#,
            "x".repeat(70_000)
        );
        assert_eq!(from_file(&big), Err(Refused::TooBig));
    }

    #[test]
    fn a_file_is_cut_to_what_a_kit_may_hold() {
        let text = format!(
            r#"{{"vanta_kit":2,"kit":{{"name":"{}","about":"{}","layout":"custom","bar":{{"icon":200}}}}}}"#,
            "n".repeat(40),
            "a".repeat(100)
        );
        let k = from_file(&text).unwrap();
        assert_eq!(k.name.chars().count(), NAME_MOST);
        assert_eq!(k.about.chars().count(), ABOUT_MOST);
        assert_eq!(k.layout, "windows");
        assert_eq!(k.bar.icon, *bar_look::range::ICON.end());
    }

    #[test]
    fn what_is_on_becomes_a_kit_that_puts_it_back() {
        let mut s = Settings::default();
        s = builtin()[6].put_on(&s);
        s.clock.face = Face::Analog;
        let mine = Kit::of(&s, "Mine", "");
        assert!(mine.worn(&s));
        assert!(mine.worn(&mine.put_on(&Settings::default())));
    }
}
