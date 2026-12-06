//! What VANTA changed in Windows that is in place right now, one line per
//! change, each with its own way back. Read from Windows and from what
//! VANTA kept, not from the settings: a tweak that was already that way
//! before VANTA is not listed, and one undone elsewhere is gone from here.

use crate::aesthetics::Looks;
use std::path::Path;

/// How one change is put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Undo {
    /// A tweak, by its id.
    Tweak(String),
    /// One of Windows' own looks, by its place in [`LOOKS`].
    Look(usize),
    TaskbarLook,
    Clock,
    Weather,
    WindowLook,
    Accent,
    AppIcons,
    Dock,
}

/// What kind of change, said under its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Tweak,
    Look,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Tweak => "Tweak",
            Kind::Look => "Look",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Its name as its own page shows it (not translated yet).
    pub title: &'static str,
    pub kind: Kind,
    pub undo: Undo,
}

/// One of Windows' looks: its name, whether two sets differ in it, and how
/// to copy it from one set to another.
type LookField = (
    &'static str,
    fn(&Looks, &Looks) -> bool,
    fn(&mut Looks, &Looks),
);

/// Windows' own looks VANTA can change.
const LOOKS: &[LookField] = &[
    (
        "Taskbar alignment",
        |a, b| a.align != b.align,
        |a, b| {
            a.align = b.align;
        },
    ),
    (
        "Taskbar buttons",
        |a, b| a.combine != b.combine,
        |a, b| {
            a.combine = b.combine;
        },
    ),
    (
        "Search on the taskbar",
        |a, b| a.search != b.search,
        |a, b| {
            a.search = b.search;
        },
    ),
    (
        "Task view button",
        |a, b| a.task_view != b.task_view,
        |a, b| {
            a.task_view = b.task_view;
        },
    ),
    (
        "Hide the taskbar by itself",
        |a, b| a.auto_hide != b.auto_hide,
        |a, b| a.auto_hide = b.auto_hide,
    ),
    (
        "Small taskbar icons",
        |a, b| a.small_icons != b.small_icons,
        |a, b| a.small_icons = b.small_icons,
    ),
    (
        "Shortcut arrows",
        |a, b| a.arrows != b.arrows,
        |a, b| {
            a.arrows = b.arrows;
        },
    ),
    (
        "Icons on the desktop",
        |a, b| a.desktop_icons != b.desktop_icons,
        |a, b| a.desktop_icons = b.desktop_icons,
    ),
    (
        "Light or dark apps",
        |a, b| a.dark_apps != b.dark_apps,
        |a, b| a.dark_apps = b.dark_apps,
    ),
    (
        "Light or dark taskbar and Start",
        |a, b| a.dark_system != b.dark_system,
        |a, b| a.dark_system = b.dark_system,
    ),
    (
        "Transparency effects",
        |a, b| a.transparency != b.transparency,
        |a, b| a.transparency = b.transparency,
    ),
    (
        "Accent colour on title bars",
        |a, b| a.accent_titles != b.accent_titles,
        |a, b| a.accent_titles = b.accent_titles,
    ),
    (
        "Seconds on the clock",
        |a, b| a.seconds != b.seconds,
        |a, b| {
            a.seconds = b.seconds;
        },
    ),
];

/// The looks that differ between what is set and what was there before.
fn looks_changed(have: &Looks, before: &Looks) -> Vec<Change> {
    LOOKS
        .iter()
        .enumerate()
        .filter(|(_, (_, differs, _))| differs(have, before))
        .map(|(i, (title, _, _))| Change {
            title,
            kind: Kind::Look,
            undo: Undo::Look(i),
        })
        .collect()
}

/// Everything in place now. Reads the registry: call it off the UI thread.
pub fn list(dir: &Path) -> Vec<Change> {
    let mut all: Vec<Change> = Vec::new();
    let mut look = |title: &'static str, undo: Undo| {
        all.push(Change {
            title,
            kind: Kind::Look,
            undo,
        });
    };
    if crate::shell_mods::load() != crate::shell_mods::Mods::default() {
        look("Taskbar, Start and File Explorer looks", Undo::TaskbarLook);
    }
    if crate::taskbar_clock::current().on {
        look("Clock and date", Undo::Clock);
    }
    if crate::weather::current().style != crate::weather::Style::Hidden {
        look("Weather", Undo::Weather);
    }
    if crate::window_look::current() != crate::window_look::Saved::default() {
        look("Window corners, border and title bars", Undo::WindowLook);
    }
    if crate::accent::current().mode != crate::accent::Mode::Windows {
        look("Accent colour", Undo::Accent);
    }
    if crate::desktop_icons::applied().is_some() {
        look("App icons", Undo::AppIcons);
    }
    if crate::dock_link::enabled() {
        look("Dock", Undo::Dock);
    }
    // Windows' own looks, only once VANTA has changed one (it then knows
    // how they were).
    if crate::system_reset::looks_file(dir).exists() {
        all.extend(looks_changed(
            &crate::aesthetics::read(),
            &crate::system_reset::looks_before(dir),
        ));
    }
    all.extend(
        tzt_core::tweaks::turned_on_here(dir)
            .into_iter()
            .map(|t| Change {
                title: t.title,
                kind: Kind::Tweak,
                undo: Undo::Tweak(t.id.to_owned()),
            }),
    );
    all
}

/// Puts one change back. `Err` says what could not be done. Slow for some:
/// call it off the UI thread.
pub fn undo(dir: &Path, undo: &Undo) -> Result<(), String> {
    match undo {
        Undo::Tweak(id) => {
            let failed = tzt_core::tweaks::apply(dir, &[(id.clone(), false)]);
            if !failed.is_empty() {
                return Err(failed.join("; "));
            }
        }
        Undo::Look(i) => {
            let Some((_, _, copy)) = LOOKS.get(*i) else {
                return Ok(());
            };
            let have = crate::aesthetics::read();
            let mut want = have.clone();
            copy(&mut want, &crate::system_reset::looks_before(dir));
            if crate::aesthetics::apply(&have, &want) {
                tzt_core::tweaks::restart_explorer();
            }
        }
        Undo::TaskbarLook => crate::shell_mods::reset(),
        Undo::Clock => crate::taskbar_clock::reset(),
        Undo::Weather => crate::weather::reset(),
        Undo::WindowLook => crate::window_look::reset(),
        Undo::Accent => crate::accent::reset(),
        Undo::AppIcons => {
            crate::desktop_icons::restore_all();
        }
        Undo::Dock => {
            crate::dock_link::set_enabled(false);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_looks_that_differ_are_listed_and_each_goes_back_alone() {
        let before = Looks {
            align: 1,
            task_view: true,
            arrows: true,
            ..Looks::default()
        };
        let mut have = before.clone();
        assert!(looks_changed(&have, &before).is_empty());
        have.align = 0;
        have.arrows = false;
        have.seconds = true;
        let changed = looks_changed(&have, &before);
        let titles: Vec<_> = changed.iter().map(|c| c.title).collect();
        assert_eq!(
            titles,
            [
                "Taskbar alignment",
                "Shortcut arrows",
                "Seconds on the clock"
            ]
        );
        // Undoing one leaves the others as they are.
        let Undo::Look(i) = changed[1].undo else {
            panic!("a look");
        };
        let mut want = have.clone();
        (LOOKS[i].2)(&mut want, &before);
        assert!(want.arrows);
        assert_eq!((want.align, want.seconds), (0, true));
        assert_eq!(looks_changed(&want, &before).len(), 2);
    }

    #[test]
    fn every_look_windows_has_is_covered_once() {
        // Each field flipped alone is seen by exactly one entry.
        let base = Looks::default();
        let flips: [fn(&mut Looks); 13] = [
            |l| l.align = 1,
            |l| l.combine = 1,
            |l| l.search = 1,
            |l| l.task_view = true,
            |l| l.auto_hide = true,
            |l| l.small_icons = true,
            |l| l.arrows = true,
            |l| l.desktop_icons = true,
            |l| l.dark_apps = true,
            |l| l.dark_system = true,
            |l| l.transparency = true,
            |l| l.accent_titles = true,
            |l| l.seconds = true,
        ];
        assert_eq!(flips.len(), LOOKS.len());
        for (i, flip) in flips.iter().enumerate() {
            let mut l = base.clone();
            flip(&mut l);
            let changed = looks_changed(&l, &base);
            assert_eq!(changed.len(), 1, "{i}");
            assert_eq!(changed[0].undo, Undo::Look(i));
        }
    }
    proptest::proptest! {
        /// Whatever was changed, the list has one line for each look that
        /// differs, and undoing the lines one by one, in any order, takes
        /// one off each time and ends with nothing left.
        #[test]
        fn undoing_every_line_leaves_nothing(mask in 0u32..(1 << 13), order in proptest::collection::vec(0usize..13, 13)) {
            let before = Looks::default();
            let mut have = before.clone();
            let flips: [fn(&mut Looks); 13] = [
                |l| l.align = 1,
                |l| l.combine = 1,
                |l| l.search = 1,
                |l| l.task_view = true,
                |l| l.auto_hide = true,
                |l| l.small_icons = true,
                |l| l.arrows = true,
                |l| l.desktop_icons = true,
                |l| l.dark_apps = true,
                |l| l.dark_system = true,
                |l| l.transparency = true,
                |l| l.accent_titles = true,
                |l| l.seconds = true,
            ];
            for (i, flip) in flips.iter().enumerate() {
                if mask & (1 << i) != 0 {
                    flip(&mut have);
                }
            }
            let mut left = looks_changed(&have, &before);
            proptest::prop_assert_eq!(left.len(), mask.count_ones() as usize);
            for pick in order {
                if left.is_empty() {
                    break;
                }
                let Undo::Look(i) = left[pick % left.len()].undo else {
                    panic!("a look");
                };
                (LOOKS[i].2)(&mut have, &before);
                let now = looks_changed(&have, &before);
                proptest::prop_assert_eq!(now.len(), left.len() - 1);
                left = now;
            }
            proptest::prop_assert!(left.is_empty());
            proptest::prop_assert_eq!(have, before);
        }
    }
}
