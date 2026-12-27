//! General's "Backup" (`07` P8): everything chosen in VANTA saved in one
//! file, and put back from one ([`crate::backup`]).
//!
//! A restore is asked about first, in a dialog that says what the file is;
//! then VANTA starts again with it, and a toast offers to undo it.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, PoisonError};

use chrono::Datelike;
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::dialog::Dialog;
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::Message;
use vanta_ui::widgets::{Context, Widget};
use vanta_ui::window::{WeakWindow, Window};
use windows::core::Result;

use super::aesthetics_kits::UNDO_FOR;
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::backup::{self, Failed, Restored, Summary};
use crate::file_dialog::{self, FileDialog, Owner};
use crate::i18n::{arabic, tr, trf};

/// The rows.
const SAVE: usize = 0;
const RESTORE: usize = 1;
/// The dialog's action that restores.
const YES: usize = 1;

/// What is asked of Windows (tests: a stand-in).
pub trait Files: Send + Sync {
    /// Where to save a file offered as `name`; none when left.
    fn save_as(&self, name: &str, owner: Option<Owner>) -> Option<PathBuf>;
    /// Which file to read; none when left.
    fn choose(&self, owner: Option<Owner>) -> Option<PathBuf>;
    /// Shows a file just saved.
    fn show(&self, file: &Path);
    /// Starts VANTA again, on the app's thread.
    fn start_again(&self);
}

struct Windows;

fn ask<R>(owner: Option<Owner>, f: impl FnOnce(FileDialog) -> R) -> R {
    file_dialog::over(owner, |d| {
        let mut d = d.add_filter(file_dialog::kind(tr("VANTA backup")), &[backup::EXTENSION]);
        if let Some(folder) = crate::report::start_folder() {
            d = d.set_directory(folder);
        }
        f(d)
    })
}

impl Files for Windows {
    fn save_as(&self, name: &str, owner: Option<Owner>) -> Option<PathBuf> {
        ask(owner, |d| d.set_file_name(name).save_file())
    }

    fn choose(&self, owner: Option<Owner>) -> Option<PathBuf> {
        ask(owner, FileDialog::pick_file)
    }

    fn show(&self, file: &Path) {
        crate::report::show_in_explorer(file);
    }

    fn start_again(&self) {
        if let Some(app) = super::App::running() {
            app.restart();
        }
    }
}

static FILES: Mutex<Option<Arc<dyn Files>>> = Mutex::new(None);

/// Tests: what stands in for Windows (none: Windows).
pub fn use_fake(files: Option<Arc<dyn Files>>) {
    *FILES.lock().unwrap_or_else(PoisonError::into_inner) = files;
    STATE.with(|s| *s.borrow_mut() = State::default());
}

fn files() -> Arc<dyn Files> {
    FILES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| Arc::new(Windows))
}

/// The section, while its window lasts (kept by the page).
struct Shown {
    cx: Rc<Context>,
    group: SettingGroup,
    choose: Button,
    dialog: Option<Dialog>,
}

#[derive(Default)]
struct State {
    shown: Weak<Shown>,
    window: Option<WeakWindow>,
    /// A file is being asked for, written or read: one at a time.
    busy: bool,
    /// What went wrong last, and in which row.
    failed: Option<(usize, Failed)>,
    /// The backup asked about.
    asking: Option<(PathBuf, Summary)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn shown() -> Option<Rc<Shown>> {
    STATE.with(|s| s.borrow().shown.upgrade())
}

fn note(row: usize) -> Option<Note> {
    let (at, why) = STATE.with(|s| s.borrow().failed)?;
    (at == row).then(|| Note {
        level: Level::Danger,
        text: tr(why.text()).to_owned(),
    })
}

/// Says what went wrong in `row` (none: nothing did).
fn say(failed: Option<(usize, Failed)>) {
    let was = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().failed, failed));
    if was == failed {
        return;
    }
    let Some(s) = shown() else {
        return;
    };
    let me = Rc::clone(&s);
    s.cx.change_tree(move |tree| {
        for (i, row) in me.group.rows().iter().enumerate() {
            if let Err(e) = row.set_note(tree, note(i), false) {
                crate::log::error("backup", &e);
            }
        }
    });
}

/// `row` says what is being done, or again what it does.
fn doing(row: usize, what: Option<&'static str>) {
    if let Some(r) = shown().as_ref().and_then(|s| s.group.rows().get(row)) {
        let (name, caption) = ROWS[row];
        if let Err(e) = r.set_text(tr(name), Some(tr(what.unwrap_or(caption)))) {
            crate::log::error("backup", &e);
        }
    }
}

/// Asks for a file with `ask`, then runs `job` on it while `row` says
/// `what`, both on a thread, unless one runs; then `then` here with what
/// it gave (none: the question was left).
fn work<A: 'static, T: Send + 'static>(
    row: usize,
    what: &'static str,
    ask: impl FnOnce() -> Option<A> + Send + 'static,
    job: impl FnOnce(A) -> T + Send + 'static,
    then: impl FnOnce(Option<T>) + Send + 'static,
) {
    let Some(poster) = shown().and_then(|s| s.cx.ui.poster().ok()) else {
        return;
    };
    if STATE.with(|s| std::mem::replace(&mut s.borrow_mut().busy, true)) {
        return;
    }
    say(None);
    let started = std::thread::Builder::new()
        .name("vanta-backup".into())
        .spawn(move || {
            let got = ask().map(|a| {
                poster.post(move || doing(row, Some(what)));
                job(a)
            });
            poster.post(move || {
                STATE.with(|s| s.borrow_mut().busy = false);
                doing(row, None);
                then(got);
            });
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().busy = false);
        crate::log::error("backup", &e);
    }
}

/// "Save…": asks where, writes the backup there and shows it.
fn save() {
    let (files, owner) = (files(), Owner::clicked());
    let asked = Arc::clone(&files);
    work(
        SAVE,
        "Saving…",
        move || asked.save_as(&backup::file_name(), owner),
        move |to| {
            let saved = backup::save_to(&to);
            if saved.is_ok() {
                files.show(&to);
            }
            saved.err()
        },
        |failed| say(failed.flatten().map(|e| (SAVE, e))),
    );
}

/// "Choose a file…": asks which, looks into it, then asks whether to
/// restore it.
fn choose() {
    let (files, owner) = (files(), Owner::clicked());
    work(
        RESTORE,
        "Reading the file…",
        move || files.choose(owner),
        |from| backup::read_from(&from).map(|s| (from, s)),
        |chosen| match chosen {
            None => {}
            Some(Err(e)) => say(Some((RESTORE, e))),
            Some(Ok(asking)) => {
                STATE.with(|s| s.borrow_mut().asking = Some(asking));
                rebuild();
            }
        },
    );
}

/// The restore was agreed to: staged, and VANTA starts again.
fn restore(from: PathBuf) {
    let files = files();
    work(
        RESTORE,
        "Restoring…",
        move || Some(from),
        |from| backup::restore_from(&from),
        move |done| match done {
            Some(Err(e)) => say(Some((RESTORE, e))),
            _ => files.start_again(),
        },
    );
}

/// The page made again, with the dialog or without.
fn rebuild() {
    let Some(ui) = shown().map(|s| Rc::clone(&s.cx.ui)) else {
        return;
    };
    let again = || {
        let Some(s) = super::App::running().and_then(|app| app.settings()) else {
            return;
        };
        s.again("General");
    };
    if let Err(e) = ui.after(std::time::Duration::ZERO, again) {
        crate::log::error("backup", &e);
    }
}

/// A backup's day (`2026-01-31`) as the app writes one: "31 January 2026".
fn day(made: &str) -> String {
    let Ok(d) = chrono::NaiveDate::parse_from_str(made.trim(), "%Y-%m-%d") else {
        return made.to_owned();
    };
    let months = super::clock::words().months;
    let month = months[(d.month0() as usize).min(11)];
    trf("{} {} {}", &[&d.day(), &month, &d.year()])
}

/// What the dialog says of the backup.
fn about(s: &Summary) -> String {
    let mut text = trf(
        "It was made on {}. It replaces what you chose in VANTA on this PC, and VANTA restarts. You can undo it after.",
        &[&day(&s.made)],
    );
    if s.icons {
        text.push(' ');
        text.push_str(tr(
            "Windows may ask for permission once, for the icons every user shares.",
        ));
    }
    text
}

/// Builds the group into the General page, and the dialog while a backup
/// is asked about.
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let title = Label::new(&cx, b.tree(), tr("Backup"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);

    let mut rows = Vec::new();
    let mut buttons = Vec::new();
    let made = [("Save…", save as fn()), ("Choose a file…", choose)];
    for (i, (label, act)) in made.into_iter().enumerate() {
        let (name, caption) = ROWS[i];
        let button =
            Button::new(&cx, b.tree(), tr(label), Variant::Secondary)?.describe(tr(caption));
        button.on_invoke(act);
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(name),
            Some(tr(caption)),
            Trailing::Control(button.node()),
        )?
        .noted(b.tree(), None)?;
        row.set_note(b.tree(), note(i), false)?;
        index.add(
            name,
            arabic(name),
            ("General", arabic("General")),
            Spot {
                page,
                row: row.node(),
                scroll: Some(frame.scroll().clone()),
                control: Some(button.node()),
            },
        );
        rows.push(row);
        buttons.push(button);
    }
    let group = SettingGroup::new(&cx, b.tree(), tr("Backup"), rows)?;
    b.tree().append(column, group.node());
    b.live(group.clone());
    for button in &buttons {
        b.live(button.clone());
    }

    let asking = STATE.with(|s| s.borrow().asking.clone());
    let dialog = match asking {
        None => None,
        Some((from, summary)) => {
            let layer = b.layer().clone();
            let d = Dialog::new(
                &cx,
                &layer,
                b.tree(),
                tr("Restore this backup?"),
                &about(&summary),
                &[
                    (tr("Cancel"), Variant::Secondary),
                    (tr("Restore and restart"), Variant::Primary),
                ],
            )?;
            d.on_pick(move |i| {
                if i == YES {
                    restore(from.clone());
                }
            });
            d.on_close(|| STATE.with(|s| s.borrow_mut().asking = None));
            b.floating(d.clone());
            Some(d)
        }
    };
    let section = Rc::new(Shown {
        cx,
        group,
        choose: buttons.remove(RESTORE),
        dialog,
    });
    STATE.with(|s| s.borrow_mut().shown = Rc::downgrade(&section));
    b.keep(section);
    Ok(())
}

/// The rows: their names, and what each does.
const ROWS: [(&str, &str); 2] = [
    (
        "Save a backup",
        "Everything you chose in VANTA, in one file. Wallpapers stay where they are.",
    ),
    (
        "Restore from a backup",
        "Puts back what a backup holds, from this PC or another.",
    ),
];

/// The window is made: a backup asked about is asked about in it.
pub fn wire(window: &Window) {
    let asking = STATE.with(|s| {
        let mut s = s.borrow_mut();
        // A question the window was closed with is not asked again in the
        // next one.
        if super::page_sheet::another(s.window.as_ref(), window) {
            s.asking = None;
        }
        s.window = Some(window.downgrade());
        s.asking.is_some()
    });
    let Some(s) = shown().filter(|_| asking) else {
        return;
    };
    let Some(d) = &s.dialog else {
        return;
    };
    // Closed, the dialog gives the keyboard back to what asked.
    window.focus(Some(s.choose.node()), None);
    if let Err(e) = d.open(window, window.focus_shown()) {
        crate::log::error("backup", &e);
    }
}

/// What a restore's toast says.
pub fn message(r: &Restored) -> Message {
    if !r.undo {
        return Message::new(
            Icon::CircleCheck,
            tr("Restore undone"),
            tr("Everything is as it was before it."),
        )
        .tone(Tone::Ok);
    }
    Message::new(
        Icon::CircleCheck,
        tr("Backup restored"),
        trf("VANTA is as it was on {}.", &[&day(&r.made)]),
    )
    .tone(Tone::Ok)
    .action(tr("Undo"))
    .lasts(UNDO_FOR)
}

/// VANTA started with a backup restored: says so, with a way back, and
/// puts on the app icons' looks it brought.
pub fn restored(app: &super::App, r: &Restored) -> Result<()> {
    let Some(ui) = app.ui() else {
        return Ok(());
    };
    if r.undo {
        super::toasts::show_with(&ui, message(r), undo)?;
    } else {
        super::toasts::show(&ui, message(r))?;
    }
    if r.icons {
        super::apps_packs::wear_again(&ui);
    }
    Ok(())
}

/// The toast's Undo: what was chosen before the restore, and VANTA starts
/// again.
fn undo() {
    let files = files();
    let staged = std::thread::Builder::new()
        .name("vanta-backup".into())
        .spawn({
            let poster = vanta_ui::Ui::current().and_then(|ui| ui.poster().ok());
            move || {
                let done = backup::undo_restore();
                let Some(poster) = poster else {
                    return;
                };
                poster.post(move || match done {
                    Ok(()) => files.start_again(),
                    Err(e) => not_undone(e),
                });
            }
        });
    if let Err(e) = staged {
        crate::log::error("backup", &e);
    }
}

fn not_undone(why: Failed) {
    let Some(ui) = vanta_ui::Ui::current() else {
        return;
    };
    let message = Message::new(
        Icon::TriangleExclamationPoint,
        tr("The restore was not undone"),
        tr(why.text()),
    )
    .tone(Tone::Warn);
    if let Err(e) = super::toasts::show(&ui, message) {
        crate::log::error("backup", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_is_named_by_its_day() {
        crate::i18n::set_language("en");
        assert_eq!(day("2026-01-31"), "31 January 2026");
        // A made-up one is said as it is.
        assert_eq!(day("soon"), "soon");
        let s = Summary {
            made: "2026-01-31".into(),
            ..Summary::default()
        };
        assert!(about(&s).starts_with("It was made on 31 January 2026."));
        assert!(!about(&s).contains("permission"));
        assert!(about(&Summary { icons: true, ..s }).contains("permission"));
    }
}
