//! The app's fonts. Nothing is bundled: the files are read from the fonts
//! installed in Windows.
//!
//! - The brand font, Thmanyah, is used for everything when it is installed
//!   (for the current user or for all users).
//! - Otherwise text is drawn with egui's default fonts, and Arabic with
//!   Windows' own Segoe UI, which every Windows 10 and 11 has.
//!
//! A different installed font can be chosen in Settings; `set_preferred`
//! takes its family name.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The key of the brand (or chosen) font in [`egui::FontDefinitions`].
pub const BRAND: &str = "brand";
/// The key of the Arabic fallback.
const ARABIC_FALLBACK: &str = "segoe-ui";
/// The font family the game overlay draws in: a bold cut, so small numbers
/// stay readable over any game without being drawn bigger.
/// The bold and medium families (headings, labels).
pub const HEADING: &str = "brand-heading";
pub const MEDIUM: &str = "brand-medium";
pub const OVERLAY: &str = "overlay";
const OVERLAY_BOLD: &str = "overlay-bold";

/// The folders Windows installs fonts to: the user's own, then the system's.
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(Path::new(&local).join("Microsoft\\Windows\\Fonts"));
    }
    let windir = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    dirs.push(Path::new(&windir).join("Fonts"));
    dirs
}

/// How well a font file suits body text: the regular weight of a text cut
/// first, display cuts and extreme weights last.
fn body_score(file_name: &str) -> i32 {
    let name = file_name.to_ascii_lowercase();
    let mut score = 0;
    if name.contains("regular") {
        score += 4;
    }
    if name.contains("sans") || name.contains("text") {
        score += 2;
    }
    if name.contains("medium") {
        score += 1;
    }
    for weak in ["black", "heavy", "thin", "light", "italic", "hairline"] {
        if name.contains(weak) {
            score -= 3;
        }
    }
    score
}

fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"))
}

/// The best body-text file of the installed fonts whose file name starts
/// with `prefix` (case-insensitive), e.g. `thmanyah`.
pub fn find_installed(prefix: &str) -> Option<PathBuf> {
    let prefix = prefix.to_ascii_lowercase().replace(' ', "");
    font_dirs()
        .into_iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_font_file(path))
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().replace(' ', "").starts_with(&prefix))
        })
        .max_by_key(|path| {
            let exact = path
                .file_stem()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(&prefix));
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            (
                exact,
                body_score(name),
                std::cmp::Reverse(name.len()),
                name.to_owned(),
            )
        })
}

/// The font the user chose in Settings (empty: the brand font).
static PREFERRED: Mutex<String> = Mutex::new(String::new());

/// Sets the font chosen in Settings by its family or file-name prefix;
/// empty for the brand font. Takes effect at the next
/// [`app_font_definitions`] call after a restart of the font cache
/// (`reload`).
pub fn set_preferred(name: &str) {
    if let Ok(mut p) = PREFERRED.lock() {
        *p = name.trim().to_owned();
    }
}

fn preferred() -> String {
    PREFERRED.lock().map(|p| p.clone()).unwrap_or_default()
}

/// The file of the font used for text: the chosen one, else Thmanyah.
pub fn brand_font_file() -> Option<PathBuf> {
    let chosen = preferred();
    if !chosen.is_empty() {
        if let Some(path) = find_installed(&chosen) {
            return Some(path);
        }
    }
    find_installed("thmanyah")
}

/// The bold file for the overlay: Thmanyah's bold sans if installed, else
/// Windows' Segoe UI Bold.
fn overlay_bold_file() -> Option<PathBuf> {
    let bold = |prefix: &str| {
        font_dirs()
            .into_iter()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| is_font_file(path))
            .find(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.to_ascii_lowercase().replace([' ', '-', '_'], ""))
                    .is_some_and(|n| {
                        n.starts_with(prefix)
                            && n.contains("bold")
                            && !n.contains("extrabold")
                            && !n.contains("semibold")
                    })
            })
    };
    bold("thmanyahsans").or_else(|| {
        let windir = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        let segoe = Path::new(&windir).join("Fonts\\segoeuib.ttf");
        segoe.is_file().then_some(segoe)
    })
}

/// Another weight of the text font ("bold", "medium"), when it is
/// installed next to it: "thmanyahserifdisplay-Regular.otf" →
/// "thmanyahserifdisplay-Bold.otf".
fn brand_weight(weight: &str) -> Option<PathBuf> {
    let regular = brand_font_file()?;
    let dir = regular.parent()?;
    let name = regular.file_name()?.to_str()?.to_ascii_lowercase();
    let stem = name.split(['-', '_']).next()?.to_owned();
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| is_font_file(p))
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.to_ascii_lowercase())
                .is_some_and(|n| {
                    n.starts_with(&stem)
                        && n.contains(weight)
                        && !n.contains("semi")
                        && !n.contains("extra")
                        && !n.contains("italic")
                })
        })
}

/// A heading's font: the bold cut of the text font.
pub fn heading(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(HEADING.into()))
}

/// A label's font: the medium cut of the text font.
pub fn medium(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(MEDIUM.into()))
}

fn load(path: &Path) -> Option<egui::FontData> {
    std::fs::read(path).ok().map(egui::FontData::from_owned)
}

fn build() -> egui::FontDefinitions {
    use egui::FontFamily;
    let mut defs = egui::FontDefinitions::default();

    if let Some(data) = brand_font_file().as_deref().and_then(load) {
        defs.font_data.insert(BRAND.to_owned(), Arc::new(data));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            let list = defs.families.entry(family.clone()).or_default();
            // First for text; numbers in the monospace family stay Hack's.
            if family == FontFamily::Proportional {
                list.insert(0, BRAND.to_owned());
            } else {
                list.push(BRAND.to_owned());
            }
        }
    }

    let windir = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let segoe = Path::new(&windir).join("Fonts\\segoeui.ttf");
    if let Some(data) = load(&segoe) {
        defs.font_data
            .insert(ARABIC_FALLBACK.to_owned(), Arc::new(data));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            defs.families
                .entry(family)
                .or_default()
                .push(ARABIC_FALLBACK.to_owned());
        }
    }

    // Headings and labels: the brand font's bold and medium cuts first,
    // then everything text uses (so Arabic and symbols still show).
    let text = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (family, weight) in [(HEADING, "bold"), (MEDIUM, "medium")] {
        let mut list = text.clone();
        if let Some(data) = brand_weight(weight).as_deref().and_then(load) {
            let key = format!("{BRAND}-{weight}");
            defs.font_data.insert(key.clone(), Arc::new(data));
            list.insert(0, key);
        }
        defs.families.insert(FontFamily::Name(family.into()), list);
    }

    // The overlay's family: the bold cut first, then everything text uses.
    let mut overlay = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(data) = overlay_bold_file().as_deref().and_then(load) {
        defs.font_data
            .insert(OVERLAY_BOLD.to_owned(), Arc::new(data));
        overlay.insert(0, OVERLAY_BOLD.to_owned());
    }
    defs.families
        .insert(FontFamily::Name(OVERLAY.into()), overlay);
    defs
}

static CACHE: Mutex<Option<egui::FontDefinitions>> = Mutex::new(None);

/// The app's font definitions. The font files are read once and kept;
/// [`reload`] drops them after the choice changed.
pub fn app_font_definitions() -> egui::FontDefinitions {
    let Ok(mut cache) = CACHE.lock() else {
        return build();
    };
    cache.get_or_insert_with(build).clone()
}

/// Forgets the loaded fonts, so the next [`app_font_definitions`] reads
/// the chosen font again.
pub fn reload() {
    if let Ok(mut cache) = CACHE.lock() {
        *cache = None;
    }
}

/// Changes `defs` invisibly (alternating a hair of scale on the default
/// monospace font) so `Context::set_fonts` sees new definitions and
/// rebuilds, even when only the language changed.
pub fn nudge(defs: &mut egui::FontDefinitions) {
    static FLIP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let on = !FLIP.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
    if let Some(hack) = defs.font_data.get_mut("Hack") {
        let mut data = (**hack).clone();
        data.tweak.scale = if on {
            1.0 + 2.0 * f32::EPSILON
        } else {
            1.0 - f32::EPSILON
        };
        *hack = Arc::new(data);
    }
}

/// A line for the debug log: which font file is used for text.
pub fn describe() -> String {
    match brand_font_file() {
        Some(path) => format!("fonts: text font {}", path.display()),
        None => "fonts: no brand font installed, using the default fonts".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "زر ابدأ" was read as one word: the space between two short Arabic
    /// words has to be there, and wide enough to see, in every family.
    #[test]
    fn a_space_between_two_short_arabic_words_is_kept() {
        let ctx = egui::Context::default();
        ctx.set_fonts(app_font_definitions());
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            for family in [
                egui::FontFamily::Proportional,
                egui::FontFamily::Name(HEADING.into()),
                egui::FontFamily::Name(MEDIUM.into()),
            ] {
                let width = |text: &str| {
                    ctx.fonts_mut(|f| {
                        f.layout_no_wrap(
                            text.to_owned(),
                            egui::FontId::new(14.0, family.clone()),
                            egui::Color32::WHITE,
                        )
                    })
                    .rect
                    .width()
                };
                let space = width("زر ابدأ") - width("زر") - width("ابدأ");
                // Wide enough to see. Not compared with a space on its
                // own: on a PC without the brand font that one comes
                // from another font than the Arabic letters do.
                assert!(
                    space >= 14.0 * 0.2,
                    "{family:?}: the space is {space} points wide"
                );
            }
        });
        out.textures_delta.clear();
    }

    #[test]
    fn the_regular_text_cut_is_preferred() {
        let mut files = [
            "thmanyahserifdisplay-Black.otf",
            "thmanyahserifdisplay-Regular.otf",
            "thmanyahserifdisplay-Light.otf",
            "thmanyahserifdisplay-Bold.otf",
        ];
        files.sort_by_key(|f| -body_score(f));
        assert_eq!(files[0], "thmanyahserifdisplay-Regular.otf");
        assert!(
            body_score("ThmanyahSans-Regular.otf") > body_score("thmanyahserifdisplay-Regular.otf")
        );
    }

    #[test]
    fn the_fallback_comes_after_the_default_fonts() {
        let defs = app_font_definitions();
        let list = &defs.families[&egui::FontFamily::Proportional];
        if let Some(pos) = list.iter().position(|f| f == ARABIC_FALLBACK) {
            assert!(pos > 0);
        }
    }
}
