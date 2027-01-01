//! The island's own language (the Island page's choice), whatever the rest
//! of VANTA speaks: English unless the user chose Arabic.

use std::cell::Cell;

use vanta_core::island::Language;
use vanta_ui::layout::Direction;

thread_local! {
    static ARABIC: Cell<bool> = const { Cell::new(false) };
}

/// The island speaks `language` from now on (its pages are built again by
/// whoever calls this).
pub fn set(language: Language) {
    ARABIC.set(language == Language::Arabic);
}

pub fn is_arabic() -> bool {
    ARABIC.get()
}

pub fn direction() -> Direction {
    if is_arabic() {
        Direction::Rtl
    } else {
        Direction::Ltr
    }
}

/// `english` in the island's language.
pub fn tr(english: &str) -> &str {
    if is_arabic() {
        crate::i18n::arabic(english)
    } else {
        english
    }
}

/// `template` in the island's language, its `{}` the `value`.
pub fn trf(template: &str, value: &dyn std::fmt::Display) -> String {
    tr(template).replacen("{}", &value.to_string(), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_speaks_its_own_language() {
        crate::i18n::set_language("ar");
        set(Language::English);
        assert_eq!(tr("Leave"), "Leave");
        crate::i18n::set_language("en");
        set(Language::Arabic);
        assert_eq!(tr("Leave"), crate::i18n::arabic("Leave"));
        assert_ne!(tr("Leave"), "Leave");
        assert_eq!(direction(), Direction::Rtl);
        set(Language::English);
    }
}
