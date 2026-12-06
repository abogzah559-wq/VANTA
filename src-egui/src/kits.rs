//! Kits: a taskbar theme, VANTA's clock and a look for the apps' icons, put
//! on together with one click. A few are made for VANTA; the user's own are
//! what is on now, saved under a name.

use crate::clock_face::{Clock, DateForm, Font, Style};
use crate::icon_looks::{Look, Mode};
use crate::lock_ext::LockSafe;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// One kit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Kit {
    pub name: String,
    /// The taskbar theme's id ("" = Windows' own).
    pub theme: String,
    /// VANTA draws the clock (`clock` says how).
    pub clock_on: bool,
    pub clock: Clock,
    pub icons: Look,
    /// The icons follow Windows' light and dark instead.
    pub icons_auto: bool,
}

/// How many kits of their own a user keeps.
pub const MINE_MAX: usize = 6;

fn look(mode: Mode) -> Look {
    Look {
        mode,
        ..Look::default()
    }
}

/// The kits made for VANTA; the first is Windows as it comes.
pub fn built_in() -> Vec<Kit> {
    let clock = Clock::default();
    vec![
        Kit {
            name: "Windows".into(),
            ..Kit::default()
        },
        Kit {
            name: "Midnight".into(),
            theme: "midnight".into(),
            clock_on: true,
            clock: Clock {
                style: Style::Big,
                bar_colour: [124, 108, 255],
                ..clock.clone()
            },
            icons: look(Mode::Dark),
            icons_auto: false,
        },
        Kit {
            name: "Glass".into(),
            theme: "clear".into(),
            clock_on: true,
            clock: Clock {
                style: Style::Thin,
                font: Font::Modern,
                ..clock.clone()
            },
            icons: look(Mode::Clear),
            icons_auto: false,
        },
        Kit {
            name: "Frost".into(),
            theme: "frosted".into(),
            clock_on: true,
            clock: Clock {
                style: Style::Line,
                bar_colour: [96, 205, 255],
                date: DateForm::Short,
                ..clock.clone()
            },
            icons: look(Mode::ClearDark),
            icons_auto: false,
        },
        Kit {
            name: "Candy".into(),
            theme: "pills".into(),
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
            icons_auto: false,
        },
        Kit {
            name: "Mono".into(),
            theme: "outline".into(),
            clock_on: true,
            clock: Clock {
                style: Style::Big,
                bar_colour: [255, 255, 255],
                font: Font::Modern,
                ampm: false,
                ..clock
            },
            icons: look(Mode::Dark),
            icons_auto: false,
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
            let _ = std::fs::write(p, b);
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
    Kit {
        name: name.to_owned(),
        theme: crate::shell_mods::load().taskbar_theme,
        clock_on: clock.on,
        clock: clock.clock,
        icons: icons.look,
        icons_auto: icons.auto,
    }
}

/// Whether `a` and `b` put the same things on (their names aside; a clock
/// that is off is the same clock however it was set).
pub fn same(a: &Kit, b: &Kit) -> bool {
    a.theme == b.theme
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

static BUSY: AtomicBool = AtomicBool::new(false);

/// True while a kit's icons are still being made.
pub fn busy() -> bool {
    BUSY.load(Ordering::Relaxed)
}

/// Puts a kit on: the taskbar and the clock at once, the apps' icons in the
/// background (`done` is called when they are finished). Choices made for
/// single apps stay as they are.
pub fn put_on(kit: &Kit, done: impl FnOnce() + Send + 'static) {
    let mut mods = crate::shell_mods::load();
    if mods.taskbar_theme != kit.theme {
        mods.set_theme(&kit.theme);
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
                crate::shell_mods::TASKBAR_THEMES
                    .iter()
                    .any(|(id, _)| *id == a.theme),
                "{}: no theme {}",
                a.name,
                a.theme
            );
            for b in &kits[i + 1..] {
                assert!(!same(a, b), "{} and {} are the same", a.name, b.name);
                assert_ne!(a.name, b.name);
            }
        }
        // The first one is Windows as it comes.
        assert_eq!(
            kits[0],
            Kit {
                name: "Windows".into(),
                ..Kit::default()
            }
        );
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
