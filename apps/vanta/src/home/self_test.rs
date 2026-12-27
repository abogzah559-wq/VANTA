//! The self-test (`00` §5, `08` §4; test builds only): what only a person
//! at a PC can judge, one button per check. A check needs VANTA out of its
//! way (its bar, island and overlay): it is a run of this program of its
//! own ([`super::overlay_check`]), guided in Arabic, started once this
//! VANTA has ended; when the check ends, VANTA starts again, and the row
//! says how it went.
//!
//! The reports go to `checks\<check>` in the data folder, or in the folder
//! `VANTA_CHECKS` names.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use vanta_ui::layout::NodeId;
use vanta_ui::text::Style;
use vanta_ui::tokens::TEXT_SECONDARY;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::Widget;
use vanta_ui::window::Window;
use windows::core::Result;

use super::options::Index;
use super::overlay_check::{Subject, ARG, BACK};
use super::page::Frame;
use super::page_sheet::PageSheet;
use super::settings::Spot;
use crate::i18n::{arabic, tr, trf};

/// Whether this build has it.
pub const OFFERED: bool = cfg!(debug_assertions);

/// The variable that names another folder for the reports.
const FOLDER: &str = "VANTA_CHECKS";

/// The row's name.
const NAME: &str = "Self-test";

/// What a check is called, and what it asks for.
fn words(subject: Subject) -> (&'static str, &'static str) {
    match subject {
        Subject::Overlay => (
            "Overlay in a game",
            "7 minutes of play: the overlay comes and goes.",
        ),
        Subject::Bar => (
            "VANTA bar in a game",
            "5 minutes of play: the bar is turned on and off.",
        ),
        Subject::Capture => (
            "Recording a game",
            "7 minutes: the replay and a recording come and go.",
        ),
    }
}

/// Starts a check in place of VANTA (tests: a stand-in).
pub type Starter = Arc<dyn Fn(&[String]) + Send + Sync>;

static STARTER: Mutex<Option<Starter>> = Mutex::new(None);

/// Tests: what is started in place of a check (none: the check).
pub fn use_starter(f: Option<Starter>) {
    *STARTER.lock().unwrap_or_else(PoisonError::into_inner) = f;
}

thread_local! {
    static SHEET: PageSheet = PageSheet::default();
}

/// Where the reports go.
fn folder() -> Option<PathBuf> {
    std::env::var_os(FOLDER)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(vanta_core::paths::data_dir()?.join("checks")))
}

/// How the check that left its report in `dir` went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Went {
    Never,
    /// It ended before there was enough to compare.
    Unfinished,
    Passed,
    Failed,
}

fn went(dir: &Path) -> Went {
    let Ok(text) = std::fs::read_to_string(dir.join("report.json")) else {
        return Went::Never;
    };
    let passed = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("verdict")?.get("passed")?.as_bool());
    match passed {
        Some(true) => Went::Passed,
        Some(false) => Went::Failed,
        None => Went::Unfinished,
    }
}

/// How it went, in words.
fn result(went: Went) -> &'static str {
    match went {
        Went::Never => "Not run yet",
        Went::Unfinished => "Not finished",
        Went::Passed => "Passed",
        Went::Failed => "Did not pass",
    }
}

/// A check starts in place of VANTA, which comes back after it.
fn start(subject: Subject) {
    let Some(dir) = folder().map(|f| f.join(subject.id())) else {
        return;
    };
    let args = [
        ARG.to_owned(),
        subject.id().to_owned(),
        dir.to_string_lossy().into_owned(),
        BACK.to_owned(),
    ];
    let stand_in = STARTER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    match (stand_in, super::App::running()) {
        (Some(f), _) => f(&args),
        (None, Some(app)) => app.leave_for(&args),
        (None, None) => {}
    }
}

/// The row that opens it, in Diagnostics.
pub(super) fn row(
    b: &mut Builder,
    frame: &Frame,
    page: usize,
    index: &mut Index<Spot>,
) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(NAME),
        Some(tr("Checks that need you and a game. In test builds only.")),
        Trailing::Chevron,
    )?;
    row.on_invoke(|| SHEET.with(|s| s.open("General")));
    index.add(
        NAME,
        arabic(NAME),
        ("General", arabic("General")),
        Spot {
            page,
            row: row.node(),
            scroll: Some(frame.scroll().clone()),
            control: Some(row.node()),
        },
    );
    Ok(row)
}

/// The checks, in a sheet opened from the row `from`, when it is asked for.
pub(super) fn build(b: &mut Builder, from: NodeId) -> Result<()> {
    if !SHEET.with(PageSheet::wanted) {
        return Ok(());
    }
    let cx = Rc::clone(b.cx());
    let show = Button::new(&cx, b.tree(), tr("Show the reports"), Variant::Secondary)?;
    show.on_invoke(|| {
        if let Some(dir) = folder() {
            crate::report::show_folder(&dir);
        }
    });
    let any = folder().is_some_and(|f| f.is_dir());
    show.set_enabled(any)?;
    SHEET.with(|s| {
        s.build(b, tr(NAME), from, Some(show), |b, body| {
            let how = Label::new(
                &cx,
                b.tree(),
                tr("VANTA closes while a check runs and comes back after it. The check tells you what to do, measures how smooth the game is, asks you a question at the end, and leaves its report on this PC."),
                Style::BODY,
                TEXT_SECONDARY,
            );
            b.tree().append(body, how.node());
            b.still(how);
            let mut rows = Vec::new();
            let mut buttons = Vec::new();
            for subject in Subject::ALL {
                let (name, about) = words(subject);
                let went = folder().map_or(Went::Never, |f| went(&f.join(subject.id())));
                // How it went, then what it asks for.
                let says = trf("{} · {}", &[&tr(result(went)), &tr(about)]);
                let start_it = Button::new(&cx, b.tree(), tr("Start the check"), Variant::Secondary)?
                    .named(&trf("Start the check: {}", &[&tr(name)]))
                    .describe(&says);
                start_it.on_invoke(move || start(subject));
                let row = SettingRow::new(
                    &cx,
                    b.tree(),
                    None,
                    tr(name),
                    Some(&says),
                    Trailing::Control(start_it.node()),
                )?
                .wrap(b.tree());
                rows.push(row);
                buttons.push(start_it);
            }
            let group = SettingGroup::new(&cx, b.tree(), tr(NAME), rows)?;
            b.tree().append(body, group.node());
            b.live(group);
            for button in buttons {
                b.live(button);
            }
            Ok(())
        })
    })
}

/// The page was made: the sheet opens when it is asked for.
pub fn wire(window: &Window) {
    SHEET.with(|s| s.wire(window));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_says_how_its_check_went() {
        let dir = std::env::temp_dir().join(format!("vanta-self-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(went(&dir), Went::Never);
        let file = dir.join("report.json");
        for (text, says) in [
            (r#"{"verdict":{"passed":true}}"#, Went::Passed),
            (r#"{"verdict":{"passed":false}}"#, Went::Failed),
            (r#"{"verdict":null}"#, Went::Unfinished),
            ("half", Went::Unfinished),
        ] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(went(&dir), says, "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
