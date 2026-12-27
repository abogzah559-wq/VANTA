//! The UI's typography as the settings keep it (`03` F3.3): the font
//! (`ui_font`) and the digits (`digits`), read into the toolkit's terms.

use vanta_ui::text::{Digits, Fonts, UiFont};

/// `ui_font` as the fonts installed now allow: empty is the bundled fonts;
/// "thmanyah" is Thmanyah when it is installed; anything else names an
/// installed family, matched without case or spaces (0.1.0's "segoeui"
/// is Segoe UI). A font that is not installed is the bundled fonts:
/// nothing depends on it (`01` §6).
pub fn font(stored: &str, fonts: &Fonts) -> UiFont {
    let stored = stored.trim();
    let found = if stored.is_empty() {
        None
    } else if stored.eq_ignore_ascii_case("thmanyah") {
        fonts.thmanyah()
    } else {
        fonts.find_installed(stored).or_else(|| {
            let bare = squeezed(stored);
            fonts.installed().into_iter().find(|f| squeezed(f) == bare)
        })
    };
    found.map_or(UiFont::Bundled, UiFont::Installed)
}

/// `digits` as the toolkit's: Arabic-Indic only when it says so.
pub fn digits(stored: &str) -> Digits {
    if stored.trim().eq_ignore_ascii_case("arabic-indic") {
        Digits::ArabicIndic
    } else {
        Digits::Latin
    }
}

/// A family's name without case or spaces.
fn squeezed(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stored_choice_reads_as_the_fonts_allow() {
        let fonts = Fonts::new().unwrap();
        assert_eq!(font("", &fonts), UiFont::Bundled);
        assert_eq!(font("  ", &fonts), UiFont::Bundled);
        let segoe = UiFont::Installed("Segoe UI".into());
        assert_eq!(font("Segoe UI", &fonts), segoe);
        assert_eq!(font("segoe ui", &fonts), segoe);
        // 0.1.0's file-name prefixes.
        assert_eq!(font("segoeui", &fonts), segoe);
        assert_eq!(font("tahoma", &fonts), UiFont::Installed("Tahoma".into()));
        assert_eq!(font("No Such Family 3.3", &fonts), UiFont::Bundled);
        // Thmanyah: itself when installed, else the bundled fonts.
        let thmanyah = font("thmanyah", &fonts);
        match fonts.thmanyah() {
            Some(family) => assert_eq!(thmanyah, UiFont::Installed(family)),
            None => assert_eq!(thmanyah, UiFont::Bundled),
        }
    }

    #[test]
    fn digits_are_latin_unless_arabic_indic_is_stored() {
        assert_eq!(digits("arabic-indic"), Digits::ArabicIndic);
        assert_eq!(digits("latin"), Digits::Latin);
        assert_eq!(digits(""), Digits::Latin);
        assert_eq!(digits("anything"), Digits::Latin);
    }
}
