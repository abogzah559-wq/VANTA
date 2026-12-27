//! Kits (`04` S7, [`vanta_core::kit`]): VANTA's ten and those taken from
//! `.vantakit` files, kept in `<data>\kits\` (at most
//! [`kit::MINE_MOST`]). Putting one on writes the settings, every surface
//! follows them, and the old look fades into the new ([`super::fade`]);
//! what it changed is kept so Undo can put it back.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use vanta_core::kit::{self, Kit, Refused, Worn};
use vanta_core::settings::Settings;
use vanta_ui::Ui;

/// Where the kits taken from files are kept.
fn mine_dir() -> Option<PathBuf> {
    vanta_core::paths::data_dir().map(|d| d.join("kits"))
}

/// The kits taken from files, by name; each one's id is its file's name.
pub fn mine() -> Vec<Kit> {
    let Some(dir) = mine_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut kits: Vec<Kit> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("vantakit"))
        })
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).ok()?;
            let mut k = kit::from_file(&text).ok()?;
            k.id = p.file_stem()?.to_string_lossy().into_owned();
            Some(k)
        })
        .collect();
    kits.sort_by_key(|k| k.name.to_lowercase());
    kits.truncate(kit::MINE_MOST);
    kits
}

/// VANTA's ten, then those taken from files.
pub fn all() -> Vec<Kit> {
    let mut kits = kit::builtin();
    kits.extend(mine());
    kits
}

/// Why a file was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotAdded {
    /// There are [`kit::MINE_MOST`] already.
    Full,
    /// It cannot be read.
    Unreadable,
    /// It is no kit of this version.
    Refused(Refused),
    /// A kit with its name is there already.
    Twice,
}

/// The settings as saved.
fn saved() -> Settings {
    vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .unwrap_or_default()
}

/// `k` with a theme that is not here taken out.
fn known_theme(mut k: Kit) -> Kit {
    if k.theme
        .as_deref()
        .is_some_and(|id| super::theme::find(id).is_none())
    {
        k.theme = None;
    }
    k
}

/// Adds the kit in `file`; it is kept in `<data>\kits\`.
pub fn import(file: &Path) -> Result<Kit, NotAdded> {
    let have = mine();
    if have.len() >= kit::MINE_MOST {
        return Err(NotAdded::Full);
    }
    let size = std::fs::metadata(file)
        .map_err(|_| NotAdded::Unreadable)?
        .len();
    if size > kit::MOST_BYTES {
        return Err(NotAdded::Refused(Refused::TooBig));
    }
    let text = std::fs::read_to_string(file).map_err(|_| NotAdded::Unreadable)?;
    let mut k = known_theme(kit::from_file(&text).map_err(NotAdded::Refused)?);
    let named = |n: &str| n.to_lowercase();
    if kit::builtin()
        .iter()
        .chain(have.iter())
        .any(|h| named(&h.name) == named(&k.name))
    {
        return Err(NotAdded::Twice);
    }
    let dir = mine_dir().ok_or(NotAdded::Unreadable)?;
    std::fs::create_dir_all(&dir).map_err(|_| NotAdded::Unreadable)?;
    let stem = file_stem(&k.name);
    let mut id = stem.clone();
    let mut n = 2;
    while dir.join(format!("{id}.vantakit")).exists() {
        id = format!("{stem}-{n}");
        n += 1;
    }
    std::fs::write(dir.join(format!("{id}.vantakit")), kit::to_file(&k))
        .map_err(|_| NotAdded::Unreadable)?;
    k.id = id;
    Ok(k)
}

/// A file's name made from a kit's: letters and figures, the rest `-`.
fn file_stem(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let s = s.trim_matches('-').to_lowercase();
    if s.is_empty() {
        "kit".to_owned()
    } else {
        s
    }
}

/// Takes away the kit `id` taken from a file.
pub fn remove(id: &str) -> bool {
    let Some(dir) = mine_dir() else {
        return false;
    };
    std::fs::remove_file(dir.join(format!("{id}.vantakit"))).is_ok()
}

/// Writes what is on now, as a kit named `name` (cut to
/// [`kit::NAME_MOST`]), to `to`.
pub fn export(name: &str, to: &Path) -> std::io::Result<()> {
    let name: String = name.trim().chars().take(kit::NAME_MOST).collect();
    let k = Kit::of(&saved(), &name, "");
    std::fs::write(to, kit::to_file(&k))
}

/// The kit worn now, if any (the first that matches).
pub fn worn() -> Option<Kit> {
    let s = saved();
    all().into_iter().find(|k| k.worn(&s))
}

/// Puts `k` on: the settings take it, every surface follows, the old look
/// fading into the new on `ui`'s screens. What it changed, to put back;
/// none when it changed nothing.
pub fn put_on(ui: &Rc<Ui>, k: &Kit) -> Option<Worn> {
    let before = saved();
    let after = known_theme(k.clone()).put_on(&before);
    change(ui, &before, after).then(|| Worn::of(&before))
}

/// Puts back what a kit changed (its Undo).
pub fn put_back(ui: &Rc<Ui>, worn: &Worn) {
    let before = saved();
    let mut after = before.clone();
    worn.put_back(&mut after);
    change(ui, &before, after);
}

/// Saves `after` in place of `before` and has everything follow, under
/// the cross-fade; whether anything changed.
fn change(ui: &Rc<Ui>, before: &Settings, after: Settings) -> bool {
    if Worn::of(before) == Worn::of(&after) {
        return false;
    }
    let Some(dir) = vanta_core::paths::data_dir() else {
        return false;
    };
    let covers = super::fade::cover(ui, &super::fade::surfaces());
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &after) {
        super::toasts::unsaved("kits", &e);
        return false;
    }
    follow(before, &after);
    covers.fade(ui);
    super::conflicts::changed();
    true
}

/// Everything that shows follows the settings from `before` to `after`.
fn follow(before: &Settings, after: &Settings) {
    if before.bar_look != after.bar_look {
        super::bar::relook();
    }
    if before.bar_layout != after.bar_layout {
        super::bar::relayout();
    }
    if before.clock != after.clock {
        super::clock::reload();
        super::clock::changed(true);
    }
    if before.weather != after.weather {
        super::weather::reload();
        super::weather::changed(true);
    }
    // What the app runs follows it (a page shown on its own has none).
    if let Some(app) = super::App::running() {
        if before.themes != after.themes {
            if let Some(ui) = app.ui() {
                if let Err(e) = super::theme::follow(&ui, &after.themes) {
                    crate::log::error("kits", &e);
                }
            }
        }
        if before.overlay != after.overlay || before.themes != after.themes {
            app.follow_overlay();
        }
        if before.accent_now() != after.accent_now() {
            if let Err(e) = app.set_accent(after.accent_now()) {
                crate::log::error("kits", &e);
            }
        }
    }
    super::aesthetics::shown_again();
    super::aesthetics_look::shown_again();
    super::aesthetics_clock::shown_again();
    super::aesthetics_weather::shown_again();
    super::aesthetics_widgets::shown_again();
    super::aesthetics_kits::chosen_again();
}
