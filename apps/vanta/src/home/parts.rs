//! What was left out when VANTA was installed (`03` F5): the microphone or
//! capture, because it was not wanted, or because VANTA was installed
//! without an administrator. The part's page says so, with the way to add
//! it, instead of switches that could change nothing.

use std::cell::Cell;
use std::path::Path;

use vanta_core::files::{Part, CAPTURE, EFFECT, SERVICE, UNINSTALLER};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, NodeId, Props};
use vanta_ui::view::Builder;
use vanta_ui::widgets::frame::{Card, EmptyState};
use vanta_ui::widgets::Widget;
use windows::core::Result;

use crate::i18n::tr;

/// Why a part is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    NotChosen,
    /// VANTA was installed for one person, and it needs an administrator.
    ForOnePerson,
}

thread_local! {
    /// Tests: what is said to be left out.
    static FAKE: Cell<Option<(Part, Why)>> = const { Cell::new(None) };
}

/// Tests: this part is left out (none: as the files are).
pub fn use_fake(fake: Option<(Part, Why)>) {
    FAKE.set(fake);
}

/// Why `part` is not on this PC; none when it is.
pub fn left_out(part: Part) -> Option<Why> {
    if let Some((fake, why)) = FAKE.get() {
        return (fake == part).then_some(why);
    }
    let program = std::env::current_exe().ok()?;
    of_folder(program.parent()?, part)
}

/// The same for the VANTA in `dir`. One that was not installed (a build)
/// has everything as far as this goes.
fn of_folder(dir: &Path, part: Part) -> Option<Why> {
    let file = match part {
        Part::Capture => CAPTURE,
        Part::Microphone => EFFECT,
        Part::Core | Part::Machine => return None,
    };
    if !dir.join(UNINSTALLER).is_file() || dir.join(file).is_file() {
        return None;
    }
    if part == Part::Microphone && !dir.join(SERVICE).is_file() {
        return Some(Why::ForOnePerson);
    }
    Some(Why::NotChosen)
}

/// Its page, when `part` was left out: true, and the page is this alone.
pub fn say(b: &mut Builder, at: NodeId, part: Part) -> Result<bool> {
    let Some(why) = left_out(part) else {
        return Ok(false);
    };
    let (icon, text) = match (part, why) {
        (Part::Microphone, Why::NotChosen) => (
            Icon::Mic,
            "The microphone was left out when VANTA was installed. Run the installer again to add it.",
        ),
        (Part::Microphone, Why::ForOnePerson) => (
            Icon::Mic,
            "VANTA is installed for you only, and the microphone needs it installed for everyone. Run the installer again to change that.",
        ),
        _ => (
            Icon::Video,
            "Capture was left out when VANTA was installed. Run the installer again to add it.",
        ),
    };
    let cx = std::rc::Rc::clone(b.cx());
    let state = EmptyState::new(&cx, b.tree(), icon, tr(text), tr("Get the installer"))?;
    // In a card, as the pages' other empty states.
    let card = Card::new(&cx, b.tree(), 0.0)?;
    let props = b.tree().props(card.node());
    b.tree().set_props(
        card.node(),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    b.tree().append(card.content(), state.node());
    b.tree().append(at, card.node());
    b.still(card);
    state
        .action()
        .on_invoke(|| super::updates::open_page(crate::update_check::APP_VERSION));
    b.live(state);
    Ok(true)
}

/// Capture was asked for, by its shortcut or from the tray, and was left
/// out: true, and its page says so.
pub(super) fn no_capture() -> bool {
    if left_out(Part::Capture).is_none() {
        return false;
    }
    if let Some(app) = super::App::running() {
        let shown = app.open_settings().and_then(|()| match app.settings() {
            Some(s) => s.choose(super::pages::capture()),
            None => Ok(()),
        });
        if let Err(e) = shown {
            crate::log::error("capture", &e);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_left_out_only_of_a_vanta_that_was_installed() {
        let dir = std::env::temp_dir().join(format!("vanta-parts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let put = |name: &str| std::fs::write(dir.join(name), "x").unwrap();
        for part in [Part::Microphone, Part::Capture] {
            assert_eq!(of_folder(&dir, part), None);
        }
        put(UNINSTALLER);
        assert_eq!(of_folder(&dir, Part::Microphone), Some(Why::ForOnePerson));
        assert_eq!(of_folder(&dir, Part::Capture), Some(Why::NotChosen));
        put(SERVICE);
        assert_eq!(of_folder(&dir, Part::Microphone), Some(Why::NotChosen));
        put(EFFECT);
        put(CAPTURE);
        for part in [Part::Microphone, Part::Capture, Part::Core] {
            assert_eq!(of_folder(&dir, part), None);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
