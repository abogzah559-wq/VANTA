//! Pictures from inside a game (`05` C7), in the Advanced part of the
//! Capture page: experimental, and only in a build with the feature
//! `game-hook`; the others have neither the rows nor the library.
//!
//! It is chosen for each game by itself, after a dialog that says what it
//! may cost. The games an anti-cheat watches over are not listed, and one of
//! them that is pointed out is refused ([`vanta_inside::refuse`]); the
//! recorder looks again before it goes in.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::{Rc, Weak};

use vanta_core::settings::Settings;
use vanta_inside::refuse;
use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::Variant;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::dialog::Dialog;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow};
use vanta_ui::widgets::Widget;
use vanta_ui::window::Window;
use vanta_ui::Ui;
use windows::core::Result;

use super::capture_apps::{self, Of};
use super::capture_choice::{Choice, Rows};
use super::capture_page::{again, save, shown_again, Spots};
use crate::i18n::{tr, trf};

/// The games it is on for.
static GAMES: Choice = Choice {
    of: Of::Windows,
    asked: |s| s.capture_inside,
    kept: |s| &mut s.capture_inside_apps,
    on_is_kept: true,
    says: ["From inside, when it can be", "The ordinary way"],
    other: "Another game",
    another: "Another game to capture from inside",
    caption: "A game that isn't open now.",
    title: "Choose a game",
    may: |a| a.may_enter,
    first: Some(ask),
};

/// The dialog's action that turns it on.
const YES: usize = 1;

/// The game asked about.
#[derive(Debug, Clone)]
struct Asked {
    path: String,
    name: String,
    /// No anti-cheat watches over it.
    may: bool,
}

/// The rows, while the page is there.
pub(super) struct Controls {
    group: SettingGroup,
    on: Toggle,
    games: Rows,
    cx: Rc<vanta_ui::widgets::Context>,
    /// The dialog, and what it asks about.
    asks: Option<(Dialog, String)>,
}

thread_local! {
    static FAKE: Cell<bool> = const { Cell::new(false) };
    static ASKED: RefCell<Option<Asked>> = const { RefCell::new(None) };
    static UI: RefCell<Weak<Ui>> = const { RefCell::new(Weak::new()) };
    static SHOWN: RefCell<Weak<Controls>> = const { RefCell::new(Weak::new()) };
}

/// Tests: the rows are there though the build has no feature for them.
pub fn use_fake(on: bool) {
    FAKE.set(on);
    ASKED.take();
}

/// Whether this build can do it.
pub fn is_offered() -> bool {
    cfg!(feature = "game-hook") || cfg!(debug_assertions) && FAKE.get()
}

/// The programs of the games captured from inside.
pub fn games(s: &Settings) -> Vec<String> {
    if !is_offered() || !s.capture_inside {
        return Vec::new();
    }
    let may = |p: &&String| !refuse::listed(Path::new(p));
    s.capture_inside_apps.iter().filter(may).cloned().collect()
}

/// Whether an app is one to offer (it reads the drive).
pub(super) fn may_enter(path: &str) -> bool {
    is_offered()
        && !crate::hub::is_never_a_game(&capture_apps::file_of(path))
        && refuse::may_enter(Path::new(path))
}

/// Asks before the game at `path` is chosen.
fn ask(path: &str, name: &str) {
    // The switch goes back: the answer turns it.
    shown_again();
    let Some(poster) = UI.with(|ui| ui.borrow().upgrade()?.poster().ok()) else {
        return;
    };
    let (path, name) = (path.to_owned(), name.to_owned());
    // Its folder is looked at.
    let named = std::thread::Builder::new().name("capture-inside".into());
    let looks = move || {
        let may = refuse::may_enter(Path::new(&path));
        let name = capture_apps::read_name(&path, name);
        poster.post(move || {
            ASKED.set(Some(Asked { path, name, may }));
            again();
        });
    };
    if let Err(e) = named.spawn(looks) {
        crate::log::error("capture page", &e);
    }
}

/// The game whose program is `path` is asked about, as when it is chosen
/// from its folder.
pub fn add_game(path: &str) {
    GAMES.choose(path);
}

fn dialog(b: &mut Builder, asked: &Asked) -> Result<Dialog> {
    let (cx, layer) = (Rc::clone(b.cx()), b.layer().clone());
    let dialog = if asked.may {
        let title = trf("Capture {} from inside?", &[&asked.name]);
        let body = tr("VANTA loads a small library into the game. An anti-cheat may refuse it or take it for a cheat, and your account may be banned. Never use it in online games played against others.");
        let actions = [
            (tr("Cancel"), Variant::Secondary),
            (tr("Hold to turn on"), Variant::Danger),
        ];
        Dialog::new(&cx, &layer, b.tree(), &title, body, &actions)?
    } else {
        let title = trf("{} isn't captured from inside", &[&asked.name]);
        let body = tr("An anti-cheat watches over this game. It is captured the ordinary way.");
        let actions = [(tr("OK"), Variant::Primary)];
        Dialog::new(&cx, &layer, b.tree(), &title, body, &actions)?
    };
    let (path, may) = (asked.path.clone(), asked.may);
    dialog.on_pick(move |i| {
        if may && i == YES {
            let path = path.clone();
            let ui = UI.with(|ui| ui.borrow().upgrade());
            // The page is made again: not from inside its own dialog.
            if let Some(poster) = ui.and_then(|ui| ui.poster().ok()) {
                poster.post(move || GAMES.add(&path));
            }
        }
    });
    dialog.on_close(|| {
        ASKED.take();
    });
    b.floating(dialog.clone());
    Ok(dialog)
}

/// The group, at the end of `column`; `None` in a build without it.
pub(super) fn build(
    b: &mut Builder,
    column: NodeId,
    spots: &mut Spots,
) -> Result<Option<Rc<Controls>>> {
    if !is_offered() {
        return Ok(None);
    }
    let cx = Rc::clone(b.cx());
    UI.set(Rc::downgrade(&cx.ui));
    let on = spots.switch(
        b,
        "Capture from inside the game (experimental)",
        tr("VANTA copies the picture inside the games you choose. Not for games with an anti-cheat."),
    )?;
    on.1.on_change(|on| {
        save(|s| s.capture_inside = on);
        GAMES.asked_again();
    });
    let games = GAMES.build(b, spots)?;
    let mut rows: Vec<SettingRow> = vec![on.0];
    rows.extend(games.all());
    let name = tr("Capture from inside the game (experimental)");
    let group = SettingGroup::new(&cx, b.tree(), name, rows)?;
    b.tree().append(column, group.node());
    b.live(group.clone());
    games.live(b);
    let asks = match ASKED.with(|a| a.borrow().clone()) {
        Some(asked) => Some((dialog(b, &asked)?, asked.path)),
        None => None,
    };
    let controls = Rc::new(Controls {
        group,
        on: on.1,
        games,
        cx,
        asks,
    });
    SHOWN.set(Rc::downgrade(&controls));
    Ok(Some(controls))
}

impl Controls {
    pub fn show(&self, s: &Settings) -> Result<()> {
        self.on.set_on(s.capture_inside)?;
        self.games.show(s)?;
        let mut shown = vec![true];
        shown.extend(self.games.shown(s));
        let group = self.group.clone();
        self.cx.change_tree(move |tree| {
            if let Err(e) = group.show_only(tree, &shown) {
                crate::log::error("capture page", &e);
            }
        });
        Ok(())
    }
}

/// The group, while the page is there.
pub(super) fn shown() -> Option<Rc<Controls>> {
    SHOWN.with(|s| s.borrow().upgrade())
}

/// The window is made: a game asked about is asked about in it.
pub(super) fn wire(window: &Window) {
    let Some(s) = shown() else { return };
    let Some((dialog, path)) = &s.asks else {
        return;
    };
    // Closed, the dialog gives the keyboard back to what asked.
    window.focus(Some(s.games.control(path)), None);
    if let Err(e) = dialog.open(window, window.focus_shown()) {
        crate::log::error("capture page", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_games_that_may_be_entered_are_handed_to_the_recorder() {
        let mut s = Settings::default();
        s.capture_inside_apps = vec![r"D:\G\Quest.exe".into(), r"D:\G\cs2.exe".into()];
        use_fake(true);
        assert!(games(&s).is_empty(), "it is off until it is turned on");
        s.capture_inside = true;
        assert_eq!(games(&s), [r"D:\G\Quest.exe"]);
        // Only what could be a game is offered.
        assert!(may_enter(r"D:\G\Quest.exe"));
        for program in [r"D:\G\cs2.exe", r"C:\B\chrome.exe", r"C:\P\vlc.exe"] {
            assert!(!may_enter(program), "{program}");
        }
        use_fake(false);
        assert_eq!(games(&s).is_empty(), !cfg!(feature = "game-hook"));
    }
}
