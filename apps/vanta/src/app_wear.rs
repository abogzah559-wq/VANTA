//! Every app in one look (`07` P1.6): each app's own icon, as it was
//! before VANTA changed it, drawn in the look ([`crate::icon_art::looks`])
//! and put on its shortcuts in one step ([`app_apply::apply_all`]: one
//! administrator prompt); the apps' own icons back in one step
//! ([`app_apply::restore_all`]).
//!
//! An app's own icon is read where its first changed shortcut pointed
//! before VANTA (the first record of the ledger for it), so a look is never
//! drawn over another look; an app VANTA never changed is read as Windows
//! shows it.
//!
//! An app with a look of its own (`crate::app_choice`, `07` P1.3) is left
//! as it is, by a look and by Original.

use vanta_core::app_look::AppLook;
use vanta_core::ledger::{Entry, Ledger, System, Target, Value};

use crate::app_apply::{self, Dirs, Wear};
use crate::app_list::{icon_source, App, Folders};
use crate::icon_art::Canvas;

/// The side the own icon is read at: the largest an `.ico` holds.
const READ: u32 = 256;

/// What putting a look on every app did.
#[derive(Debug, Default, PartialEq)]
pub struct Done {
    /// The apps that show the look wherever they are seen.
    pub changed: usize,
    /// The apps that could not take it, each with why.
    pub failed: Vec<(String, String)>,
    /// The apps whose shortcuts for every user stayed as they were (the
    /// rights declined, or not asked for), each with why; the user's own
    /// show it.
    pub shared_kept: Vec<(String, String)>,
    /// The apps with no shortcut whose icon could change (a game, a program
    /// file).
    pub skipped: usize,
}

/// `app`'s own icon, `px` pixels: where its first changed shortcut pointed
/// before VANTA changed it (`entries`, the ledger's), else as Windows
/// shows it now; Windows' generic program icon when it has none (a
/// shortcut whose icon file is gone, a game whose launcher is not
/// installed), as the Apps page shows it. With COM; blocks.
#[must_use]
pub fn own_icon(app: &App, entries: &[Entry], px: u32) -> Option<Canvas> {
    let targets = app_apply::targets_of(app);
    let first = entries.iter().find(|e| targets.contains(&e.target));
    let image = match first {
        None => icon_source(app).and_then(|s| vanta_shell::icons::load_icon(&s, px, false).ok()),
        Some(e) => before(app, e, px),
    }
    .or_else(|| vanta_shell::icons::generic_app_icon(px))?;
    Canvas::from_bgra8_premultiplied(image.width, image.height, &image.bgra)
}

/// The icon `e`'s target showed before VANTA.
fn before(app: &App, e: &Entry, px: u32) -> Option<vanta_shell::icons::IconImage> {
    let at = |text: &str| {
        let (file, index) = location(text);
        vanta_shell::icons::load_icon_at(&expand(&file), index, px).ok()
    };
    match (&e.target, &e.before) {
        (_, Value::Icon { path, index }) => {
            vanta_shell::icons::load_icon_at(&expand(path), *index, px).ok()
        }
        (Target::Registry { .. }, Value::Registry { bytes, .. }) => at(&utf16(bytes)),
        // No icon of the user's: Windows' own for the desktop icon.
        (Target::Registry { .. }, _) => app
            .id
            .strip_prefix("desktop:")
            .and_then(default_icon)
            .and_then(|t| at(&t)),
        // A shortcut that named no icon showed its program's, an internet
        // shortcut its address's, or the packaged app's own.
        (target, _) => match (&app.program, target) {
            (Some(p), _) => vanta_shell::icons::load_icon_at(p, 0, px).ok(),
            (None, Target::ShortcutIcon { path })
                if path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("url")) =>
            {
                address_icon(path, px)
            }
            (None, _) => app
                .id
                .starts_with("shell:AppsFolder\\")
                .then(|| vanta_shell::icons::load_icon(&app.id, px, false).ok())
                .flatten(),
        },
    }
}

/// What Windows shows for the internet shortcut at `path` when it names no
/// icon: the icon of a copy of it with only its address, in a folder of
/// its own, removed after.
fn address_icon(path: &std::path::Path, px: u32) -> Option<vanta_shell::icons::IconImage> {
    use std::sync::atomic::{AtomicU32, Ordering};
    use vanta_core::ledger::windows::url;
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let text = url::text(&std::fs::read(path).ok()?);
    let address = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("URL="))?
        .to_owned();
    let dir = std::env::temp_dir().join(format!(
        "vanta-address-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).ok()?;
    let copy = dir.join("own.url");
    let plain = url::file(&format!("[InternetShortcut]\r\nURL={address}\r\n"));
    let image = std::fs::write(&copy, plain)
        .ok()
        .and_then(|()| vanta_shell::icons::load_icon(&copy.to_string_lossy(), px, false).ok());
    let _ = std::fs::remove_dir_all(&dir);
    image
}

/// A `file,index` icon location; index 0 when it names none.
fn location(text: &str) -> (String, i32) {
    match text.rsplit_once(',') {
        Some((file, n)) => match n.trim().parse() {
            Ok(i) => (file.trim_matches('"').to_owned(), i),
            Err(_) => (text.trim_matches('"').to_owned(), 0),
        },
        None => (text.trim_matches('"').to_owned(), 0),
    }
}

fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// `%NAME%`s replaced by their values.
fn expand(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match std::env::var(&after[..end]) {
                Ok(v) => {
                    out.push_str(&rest[..start]);
                    out.push_str(&v);
                    rest = &after[end + 1..];
                }
                Err(_) => {
                    out.push_str(&rest[..=start]);
                    rest = after;
                }
            },
            _ => break,
        }
    }
    out.push_str(rest);
    out
}

/// Windows' own icon for a desktop icon (`{class}`), from its class.
fn default_icon(class: &str) -> Option<String> {
    winreg::RegKey::predef(winreg::enums::HKEY_CLASSES_ROOT)
        .open_subkey(format!(r"CLSID\{class}\DefaultIcon"))
        .and_then(|k| k.get_value::<String, _>(""))
        .ok()
        .filter(|t| !t.is_empty())
}

/// Puts `look` on every app of `apps` that can take one (Auto as Windows
/// is, `dark`); the apps' own icons back for Original. `progress` hears
/// how many apps are drawn of how many. Blocks; with COM.
pub fn wear(
    sys: &mut dyn System,
    dirs: &Dirs,
    folders: &Folders,
    apps: &[App],
    look: AppLook,
    dark: bool,
    progress: &dyn Fn(usize, usize),
) -> Done {
    // An app with a look of its own keeps it (`07` P1.3).
    let own: std::collections::HashSet<String> = crate::app_choice::Choices::load(&dirs.data)
        .0
        .into_keys()
        .collect();
    let Some(key) = look.key(dark) else {
        return match app_apply::restore_all(sys, dirs, folders, &own) {
            Ok(()) => Done::default(),
            Err(why) => Done {
                failed: vec![(String::new(), why)],
                ..Done::default()
            },
        };
    };
    let entries = {
        let _held = vanta_core::ledger::lock();
        match Ledger::open(&dirs.data, sys) {
            Ok(book) => book.entries().to_vec(),
            Err(why) => {
                return Done {
                    failed: vec![(String::new(), why)],
                    ..Done::default()
                }
            }
        }
    };
    // An app with nowhere to show the look (a game with no shortcut) is
    // left out and counted: none is made for it.
    let (able, nowhere): (Vec<&App>, Vec<&App>) = apps
        .iter()
        .filter(|a| !own.contains(&a.id))
        .partition(|a| app_apply::has_place(a, dirs));
    let mut done = Done {
        skipped: nowhere.len(),
        ..Done::default()
    };
    let mut wears = Vec::new();
    for (i, app) in able.iter().enumerate() {
        match own_icon(app, &entries, READ)
            .and_then(|own| crate::icon_art::looks::ico(&own, look, dark))
        {
            Some(ico) => wears.push(Wear {
                app,
                look: key.clone(),
                ico,
            }),
            None => done
                .failed
                .push((app.name.clone(), "its icon cannot be read".to_owned())),
        }
        progress(i + 1, able.len());
    }
    let name = |id: String| {
        apps.iter()
            .find(|a| a.id == id)
            .map_or(id, |a| a.name.clone())
    };
    for (id, result) in app_apply::apply_all(sys, dirs, folders, &wears, false) {
        match result.map(|a| a.shared_kept) {
            Ok(None) => done.changed += 1,
            Ok(Some(why)) => done.shared_kept.push((name(id), why)),
            Err(why) => done.failed.push((name(id), why)),
        }
    }
    done
}

#[cfg(test)]
mod tests;
