//! Kits: the taskbar's look (a theme or parts of the user's making), the
//! Start menu's and quick settings', VANTA's clock and a look for the apps'
//! icons, put on together with one click. Ten are made for VANTA; the
//! user's own are what is on now, saved under a name, and go from one PC to
//! another as a small file.

use crate::clock_face::{BarSide, Clock, DateForm, Font, Style, Weight};
use crate::glass::Glass;
use crate::icon_looks::{Look, Mode};
use crate::lock_ext::LockSafe;
use crate::taskbar_look::{self, Back, Button, TaskbarLook};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// One kit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Kit {
    pub name: String,
    /// What it is like, in a few words.
    pub about: String,
    /// The taskbar theme's id ("" = Windows' own, "custom" = `parts`).
    pub theme: String,
    /// The taskbar's parts, for a kit that is no ready-made theme.
    pub parts: Option<TaskbarLook>,
    /// The Start menu's and quick settings' looks ("" = Windows' own).
    pub start: String,
    pub panel: String,
    /// What their glass is made of, for a kit that has them in glass.
    pub glass: Option<Glass>,
    /// VANTA draws the clock (`clock` says how).
    pub clock_on: bool,
    pub clock: Clock,
    pub icons: Look,
    /// The icons follow Windows' light and dark instead.
    pub icons_auto: bool,
}

impl Kit {
    /// The taskbar's parts this kit puts on.
    pub fn look(&self) -> TaskbarLook {
        match (&self.parts, self.theme.as_str()) {
            (Some(parts), taskbar_look::CUSTOM) => parts.clone(),
            (_, id) => taskbar_look::theme(id).unwrap_or_default(),
        }
    }
}

/// How many kits of their own a user keeps.
pub const MINE_MAX: usize = 6;

/// What a kit's file ends with.
pub const EXTENSION: &str = "vantakit";

/// A kit as it travels in a file: marked as one, so any other JSON file is
/// turned away.
#[derive(Serialize, Deserialize)]
struct Packed {
    vanta_kit: u32,
    kit: Kit,
}

/// The text of a kit's file.
pub fn pack(kit: &Kit) -> String {
    serde_json::to_string_pretty(&Packed {
        vanta_kit: 1,
        kit: kit.clone(),
    })
    .unwrap_or_default()
}

/// The kit in a file's text, made safe to put on: `None` when it is not a
/// kit's file. A theme this version doesn't know becomes Windows' own, and
/// a name is kept to a card's width.
pub fn unpack(text: &str) -> Option<Kit> {
    let packed: Packed = serde_json::from_str(text).ok()?;
    if packed.vanta_kit == 0 {
        return None;
    }
    let mut kit = packed.kit;
    kit.name = kit.name.trim().chars().take(28).collect();
    kit.about = kit.about.trim().chars().take(80).collect();
    if kit.name.is_empty() {
        return None;
    }
    let known = |id: &str, among: &[(&str, &str)]| among.iter().any(|(k, _)| *k == id);
    if kit.theme == taskbar_look::CUSTOM {
        if kit.parts.is_none() {
            kit.theme.clear();
        }
    } else {
        kit.parts = None;
        if !known(&kit.theme, crate::shell_mods::TASKBAR_THEMES) {
            kit.theme.clear();
        }
    }
    if !known(&kit.start, crate::shell_mods::START_THEMES) {
        kit.start.clear();
    }
    if !known(&kit.panel, crate::shell_mods::PANEL_THEMES) {
        kit.panel.clear();
    }
    Some(kit)
}

/// Saves a kit as a file.
pub fn export(kit: &Kit, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::write(to, pack(kit))
}

/// Reads a kit's file and keeps it among the user's own (under a free
/// name). `None` when it is no kit's file, there is no room for another, or
/// the user has that kit already.
pub fn import(from: &std::path::Path) -> Option<Kit> {
    // A kit is a few hundred bytes: anything large is something else.
    if std::fs::metadata(from).ok()?.len() > 64 * 1024 {
        return None;
    }
    let kit = unpack(&std::fs::read_to_string(from).ok()?)?;
    let mut kits = mine();
    if kits.len() >= MINE_MAX || kits.iter().any(|k| same(k, &kit)) {
        return None;
    }
    let kit = Kit {
        name: free_name(&kit.name, &kits),
        ..kit
    };
    kits.push(kit.clone());
    keep(&kits);
    Some(kit)
}

fn look(mode: Mode) -> Look {
    Look {
        mode,
        ..Look::default()
    }
}

/// The kits made for VANTA; the first is Windows as it comes.
pub fn built_in() -> Vec<Kit> {
    let clock = Clock::default();
    let kit = |name: &str, about: &str, theme: &str| Kit {
        name: name.into(),
        about: about.into(),
        theme: theme.into(),
        ..Kit::default()
    };
    vec![
        kit("Windows", "Everything as Windows comes", ""),
        Kit {
            clock_on: true,
            clock: Clock {
                style: Style::Big,
                bar_colour: [124, 108, 255],
                ..clock.clone()
            },
            icons: look(Mode::Dark),
            start: "midnight".into(),
            panel: "midnight".into(),
            ..kit("Midnight", "Deep and dark, a violet accent", "midnight")
        },
        Kit {
            clock_on: true,
            clock: Clock {
                style: Style::Thin,
                font: Font::Modern,
                ..clock.clone()
            },
            icons: look(Mode::Clear),
            start: "clear".into(),
            ..kit("Glass", "Nothing but your desktop behind", "clear")
        },
        Kit {
            clock_on: true,
            clock: Clock {
                style: Style::Line,
                bar_colour: [96, 205, 255],
                date: DateForm::Short,
                ..clock.clone()
            },
            icons: look(Mode::ClearDark),
            start: "glass".into(),
            panel: "glass".into(),
            glass: Some(Glass::default()),
            ..kit("Frost", "Frosted glass on the bar and the menus", "frosted")
        },
        Kit {
            clock_on: true,
            clock: Clock {
                style: Style::Flip,
                time_colour: Some([255, 122, 168]),
                ..clock.clone()
            },
            icons: Look {
                mode: Mode::Tinted,
                hue: 0.94,
                strength: 0.8,
            },
            ..kit("Candy", "Soft pills and a pink flip clock", "pills")
        },
        Kit {
            clock_on: true,
            clock: Clock {
                style: Style::Big,
                bar_colour: [255, 255, 255],
                font: Font::Modern,
                ampm: false,
                ..clock.clone()
            },
            icons: look(Mode::Dark),
            ..kit("Mono", "Thin outlines, black and white", "outline")
        },
        Kit {
            clock_on: true,
            clock: Clock {
                style: Style::Thin,
                time_colour: Some([255, 178, 89]),
                date_first: true,
                ..clock.clone()
            },
            icons: Look {
                mode: Mode::Tinted,
                hue: 0.07,
                strength: 0.7,
            },
            start: "midnight".into(),
            ..kit("Dusk", "A warm gradient, like the last light", "dusk")
        },
        Kit {
            parts: Some(TaskbarLook {
                back: Back::Glass,
                back_strength: 30,
                back_dim: 35,
                line: false,
                bar_corner: 16,
                bar_inset: 8,
                button: Button::Pill,
                button_opacity: 12,
                button_corner: 12,
                ..TaskbarLook::default()
            }),
            clock_on: true,
            clock: Clock {
                style: Style::Line,
                font: Font::Modern,
                weight: Weight::Regular,
                bar_colour: [255, 255, 255],
                ..clock.clone()
            },
            icons: look(Mode::Clear),
            start: "glass".into(),
            panel: "glass".into(),
            glass: Some(Glass::default()),
            ..kit(
                "Island",
                "A glass bar that floats off the edges",
                taskbar_look::CUSTOM,
            )
        },
        Kit {
            parts: Some(TaskbarLook {
                back: Back::Colour,
                back_colour: [10, 14, 12],
                back_strength: 92,
                line: false,
                button: Button::Outline,
                button_border: 1,
                button_corner: 2,
                button_opacity: 55,
                button_colour: Some([108, 229, 168]),
                mark_colour: Some([108, 229, 168]),
                ..TaskbarLook::default()
            }),
            clock_on: true,
            clock: Clock {
                style: Style::Big,
                font: Font::Mono,
                weight: Weight::Regular,
                hour24: true,
                date: DateForm::Numbers,
                time_colour: Some([108, 229, 168]),
                date_colour: Some([108, 229, 168]),
                bar: BarSide::Hidden,
                ..clock.clone()
            },
            icons: Look {
                mode: Mode::Tinted,
                hue: 0.41,
                strength: 0.85,
            },
            start: "midnight".into(),
            panel: "midnight".into(),
            ..kit(
                "Terminal",
                "Green on black, fixed-width figures",
                taskbar_look::CUSTOM,
            )
        },
        Kit {
            parts: Some(TaskbarLook {
                back: Back::Gradient,
                back_colour: [38, 20, 74],
                back_colour2: [12, 62, 92],
                back_strength: 88,
                line: false,
                bar_corner: 12,
                bar_inset: 6,
                button: Button::Square,
                button_corner: 10,
                button_opacity: 14,
                mark_colour: Some([96, 205, 255]),
                ..TaskbarLook::default()
            }),
            clock_on: true,
            clock: Clock {
                style: Style::Big,
                weight: Weight::Heavy,
                bar_colour: [96, 205, 255],
                bar: BarSide::Inner,
                plate: true,
                ..clock
            },
            icons: Look {
                mode: Mode::Tinted,
                hue: 0.58,
                strength: 0.75,
            },
            start: "glass".into(),
            panel: "glass".into(),
            glass: Some(Glass {
                tint: [26, 22, 54],
                ..Glass::default()
            }),
            ..kit(
                "Aurora",
                "Violet to teal, floating, bold figures",
                taskbar_look::CUSTOM,
            )
        },
    ]
}
fn file() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join("kits.json"))
}

static MINE: Mutex<Option<Vec<Kit>>> = Mutex::new(None);

/// The user's own kits.
pub fn mine() -> Vec<Kit> {
    MINE.lock_safe()
        .get_or_insert_with(|| {
            file()
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        })
        .clone()
}

fn keep(kits: &[Kit]) {
    if let Some(p) = file() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec_pretty(kits) {
            let _ = tzt_core::settings::write_whole(p, b);
        }
    }
    *MINE.lock_safe() = Some(kits.to_vec());
}

/// The first of "My kit", "My kit 2", … that `taken` doesn't hold.
pub fn free_name(base: &str, taken: &[Kit]) -> String {
    (1..)
        .map(|n| {
            if n == 1 {
                base.to_owned()
            } else {
                format!("{base} {n}")
            }
        })
        .find(|name| taken.iter().all(|k| k.name != *name))
        .unwrap_or_else(|| base.to_owned())
}

/// What is on now, as a kit called `name`.
pub fn now(name: &str) -> Kit {
    let clock = crate::taskbar_clock::current();
    let icons = crate::desktop_icons::Saved::load();
    let mods = crate::shell_mods::load();
    let glassy = mods.start_theme == "glass" || mods.panel_theme == "glass";
    Kit {
        name: name.to_owned(),
        about: String::new(),
        parts: (mods.taskbar_theme == taskbar_look::CUSTOM).then(|| mods.taskbar.clone()),
        theme: mods.taskbar_theme,
        start: mods.start_theme,
        panel: mods.panel_theme,
        glass: glassy.then_some(mods.glass),
        clock_on: clock.on,
        clock: clock.clock,
        icons: icons.look,
        icons_auto: icons.auto,
    }
}

/// Whether `a` and `b` put the same things on (their names aside; a clock
/// that is off is the same clock however it was set).
pub fn same(a: &Kit, b: &Kit) -> bool {
    let glassy = |k: &Kit| k.start == "glass" || k.panel == "glass";
    a.look() == b.look()
        && a.start == b.start
        && a.panel == b.panel
        && (!glassy(a) || a.glass.unwrap_or_default() == b.glass.unwrap_or_default())
        && a.clock_on == b.clock_on
        && (!a.clock_on || a.clock == b.clock)
        && a.icons_auto == b.icons_auto
        && (a.icons_auto
            || a.icons == b.icons
            || (a.icons.mode == b.icons.mode && a.icons.mode != Mode::Tinted))
}

/// Saves what is on now as a kit of the user's (`base` is "My kit" in the
/// user's language). `None` when there is no room for another, or it is
/// already one of the kits.
pub fn save_mine(base: &str) -> Option<Kit> {
    let mut kits = mine();
    let kit = now("");
    if kits.len() >= MINE_MAX || kits.iter().chain(built_in().iter()).any(|k| same(k, &kit)) {
        return None;
    }
    let kit = Kit {
        name: free_name(base, &kits),
        ..kit
    };
    kits.push(kit.clone());
    keep(&kits);
    Some(kit)
}

/// Forgets a kit of the user's.
pub fn remove_mine(name: &str) {
    let mut kits = mine();
    kits.retain(|k| k.name != name);
    keep(&kits);
}

/// The shell's add-ons with `kit` put on: its taskbar and its menus;
/// everything a kit doesn't speak of stays as it is.
pub fn on_mods(kit: &Kit, mut mods: crate::shell_mods::Mods) -> crate::shell_mods::Mods {
    mods.taskbar = kit.look();
    mods.name_theme();
    mods.start_theme.clone_from(&kit.start);
    mods.panel_theme.clone_from(&kit.panel);
    if let Some(glass) = kit.glass {
        mods.glass = glass;
    }
    mods
}

static BUSY: AtomicBool = AtomicBool::new(false);

/// True while a kit's icons are still being made.
pub fn busy() -> bool {
    BUSY.load(Ordering::Relaxed)
}

/// Puts a kit on: the taskbar and the clock at once, the apps' icons in the
/// background (`done` is called when they are finished). Choices made for
/// single apps stay as they are.
pub fn put_on(kit: &Kit, done: impl FnOnce() + Send + 'static) {
    let before = crate::shell_mods::load();
    let mods = on_mods(kit, before.clone());
    if mods != before {
        crate::shell_mods::set(&mods);
        crate::shell_mods::touch();
    }
    let clock = crate::taskbar_clock::current();
    let wanted = crate::taskbar_clock::Saved {
        on: kit.clock_on,
        // A kit without VANTA's clock leaves how it was set alone.
        clock: if kit.clock_on {
            kit.clock.clone()
        } else {
            clock.clock.clone()
        },
        // Where the clock stands is this PC's matter, not the kit's.
        stick: clock.stick,
    };
    if wanted != clock {
        crate::taskbar_clock::set(&wanted);
    }
    let mut icons = crate::desktop_icons::Saved::load();
    if icons.look == kit.icons && icons.auto == kit.icons_auto {
        done();
        return;
    }
    icons.look = kit.icons;
    icons.auto = kit.icons_auto;
    icons.save();
    if BUSY.swap(true, Ordering::AcqRel) {
        // Icons are being made already: those in the file now are the
        // ones wanted, and the next kit put on makes them.
        done();
        return;
    }
    let _ = std::thread::Builder::new()
        .name("kit-icons".into())
        .spawn(move || {
            let apps = crate::desktop_icons::scan(icons.places());
            // The latest choice, should another kit have been picked
            // while the desktop was read.
            let latest = crate::desktop_icons::Saved::load();
            crate::desktop_icons::apply(&latest, &apps);
            BUSY.store(false, Ordering::Release);
            done();
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_made_kits_are_all_different_and_use_real_themes() {
        let kits = built_in();
        for (i, a) in kits.iter().enumerate() {
            assert!(
                a.theme == taskbar_look::CUSTOM && a.parts.is_some()
                    || crate::shell_mods::TASKBAR_THEMES
                        .iter()
                        .any(|(id, _)| *id == a.theme),
                "{}: no theme {}",
                a.name,
                a.theme
            );
            assert!(!a.about.is_empty(), "{} says nothing of itself", a.name);
            // A kit comes back whole from its own file.
            assert_eq!(unpack(&pack(a)).as_ref(), Some(a), "{}", a.name);
            for b in &kits[i + 1..] {
                assert!(!same(a, b), "{} and {} are the same", a.name, b.name);
                assert_ne!(a.name, b.name);
            }
        }
        assert_eq!(kits.len(), 10);
        // The first one is Windows as it comes.
        assert!(same(&kits[0], &Kit::default()));
        assert_eq!(on_mods(&kits[0], Default::default()), Default::default());
    }

    #[test]
    fn a_kit_puts_on_its_taskbar_and_menus_and_nothing_else() {
        let kits = built_in();
        let island = kits.iter().find(|k| k.name == "Island").unwrap();
        let before = crate::shell_mods::Mods {
            hide_start: true,
            icon_size: "large".into(),
            files_theme: "seamless".into(),
            ..Default::default()
        };
        let on = on_mods(island, before.clone());
        assert_eq!(on.taskbar_theme, taskbar_look::CUSTOM);
        assert_eq!(on.taskbar.bar_inset, 8);
        assert_eq!(
            (on.start_theme.as_str(), on.panel_theme.as_str()),
            ("glass", "glass")
        );
        // What a kit doesn't speak of stays.
        assert!(on.hide_start && on.icon_size == "large" && on.files_theme == "seamless");
        // A ready-made theme is named as that theme.
        let midnight = on_mods(&kits[1], before);
        assert_eq!(midnight.taskbar_theme, "midnight");
    }

    #[test]
    fn only_a_kits_file_is_taken_and_it_is_made_safe() {
        assert!(unpack("").is_none());
        assert!(unpack("{}").is_none());
        assert!(
            unpack(r#"{"name":"x","theme":"clear"}"#).is_none(),
            "a bare kit is not a file"
        );
        assert!(
            unpack(r#"{"vanta_kit":1,"kit":{"name":"  "}}"#).is_none(),
            "no name"
        );
        let odd = unpack(
            r#"{"vanta_kit":1,"kit":{"name":"A very long name that would never fit on a card at all","theme":"nope","start":"<script>","panel":"glass"}}"#,
        )
        .unwrap();
        assert_eq!(odd.name.chars().count(), 28);
        assert_eq!(
            (odd.theme.as_str(), odd.start.as_str(), odd.panel.as_str()),
            ("", "", "glass")
        );
        // "custom" without parts is Windows' own.
        let bare = unpack(r#"{"vanta_kit":1,"kit":{"name":"x","theme":"custom"}}"#).unwrap();
        assert_eq!(bare.theme, "");
    }

    proptest::proptest! {
        /// Whatever a file holds, reading it never panics, and what comes
        /// out names only looks this version has.
        #[test]
        fn any_text_is_read_safely(text in ".{0,300}", theme in "[a-z]{0,8}", start in "[a-z<>]{0,8}") {
            let _ = unpack(&text);
            let file = format!(r#"{{"vanta_kit":1,"kit":{{"name":"k","theme":"{theme}","start":"{start}"}}}}"#);
            if let Some(kit) = unpack(&file) {
                proptest::prop_assert!(crate::shell_mods::TASKBAR_THEMES.iter().any(|(id, _)| *id == kit.theme));
                proptest::prop_assert!(crate::shell_mods::START_THEMES.iter().any(|(id, _)| *id == kit.start));
            }
        }
    }

    #[test]
    fn kits_are_the_same_whatever_they_are_called() {
        let kits = built_in();
        let renamed = Kit {
            name: "Mine".into(),
            ..kits[1].clone()
        };
        assert!(same(&kits[1], &renamed));
        // With the clock off, how it was set doesn't matter.
        let mut off = kits[0].clone();
        off.clock.style = Style::Flip;
        assert!(same(&kits[0], &off));
        // A tint of another colour is another kit.
        let mut pink = kits[4].clone();
        pink.icons.hue = 0.3;
        assert!(!same(&kits[4], &pink));
    }

    #[test]
    fn a_new_kit_gets_the_first_free_name() {
        let named = |n: &str| Kit {
            name: n.into(),
            ..Kit::default()
        };
        assert_eq!(free_name("My kit", &[]), "My kit");
        assert_eq!(free_name("My kit", &[named("My kit")]), "My kit 2");
        assert_eq!(
            free_name("My kit", &[named("My kit"), named("My kit 3")]),
            "My kit 2"
        );
    }

    #[test]
    fn an_old_kit_file_still_reads() {
        let kit: Kit = serde_json::from_str(r#"{"name":"Old","theme":"clear"}"#).expect("a kit");
        assert_eq!(kit.theme, "clear");
        assert!(!kit.clock_on);
    }

    proptest::proptest! {
        /// The name a new kit gets is never one already taken, and is the
        /// plain name whenever that one is free.
        #[test]
        fn a_new_kits_name_is_always_free(
            base in "[A-Za-z ]{1,10}",
            taken in proptest::collection::vec(0u32..12, 0..10),
        ) {
            let taken: Vec<Kit> = taken
                .into_iter()
                .map(|n| Kit {
                    name: if n <= 1 { base.clone() } else { format!("{base} {n}") },
                    ..Kit::default()
                })
                .collect();
            let name = free_name(&base, &taken);
            proptest::prop_assert!(taken.iter().all(|k| k.name != name));
            if taken.iter().all(|k| k.name != base) {
                proptest::prop_assert_eq!(name, base);
            }
        }
    }
}
