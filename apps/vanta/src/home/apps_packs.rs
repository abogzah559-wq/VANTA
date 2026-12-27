//! The Apps page's last rows (`07` P1.9): icon packs, every app's look
//! in one file to keep or to hand on ([`crate::app_pack`], 0.1.0's
//! "Import…" and "Export…"), and "Restore all originals" behind a slide
//! to confirm: each app's own choice gone, the look for every app
//! Original, every app's own icon back, in one step.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use vanta_core::app_look::{AppLook, Look};
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style as Type;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::slide::SlideConfirm;
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use crate::app_choice::{self, Choices};
use crate::app_list::{App, Folders};
use crate::app_pack::{self, Named, Refused, Taken, EXT};
use crate::app_picture::{self, Given};
use crate::file_dialog::{self, FileDialog, Owner};
use crate::i18n::{tr, trn};

/// What the packs' row says (0.1.0's).
const PACKS: &str =
    "All these choices in one file, to keep or to share. Taking a pack dresses the apps it names.";
/// What Restore all originals does.
const RESTORE: &str =
    "Every app gets its own icon back, and the look for every app becomes Original.";

thread_local! {
    /// What the last pack saved or taken did, said in its row until the
    /// settings window opens again.
    static SAID: RefCell<Option<String>> = const { RefCell::new(None) };
    /// A pack being read or written.
    static WORKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A pack was taken and its looks are being put on.
    static TAKEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static UI: RefCell<Weak<Ui>> = RefCell::default();
}

/// A new settings window: nothing said yet.
pub fn fresh() {
    SAID.with(|s| *s.borrow_mut() = None);
}

/// What was chosen is on the apps, but on `failed` of them: a pack taken
/// says so.
pub(super) fn put_on(failed: usize) {
    if !TAKEN.with(|t| t.replace(false)) || failed == 0 {
        return;
    }
    SAID.with(|s| {
        if let Some(words) = s.borrow_mut().as_mut() {
            words.push(' ');
            words.push_str(&trn("{} apps could not take it", failed as u64, &[&failed]));
            words.push('.');
        }
    });
}

/// What the packs' row says now (tests).
pub fn said() -> Option<String> {
    SAID.with(|s| s.borrow().clone())
}

/// Whether a pack is being read or written (tests).
pub fn working() -> bool {
    WORKING.with(std::cell::Cell::get)
}

/// Whether the apps are being changed: nothing else changes them then.
fn busy() -> bool {
    working() || super::apps_editor::busy() || super::apps_looks::busy()
}

/// The packs' row: what it does, or what the last pack did, and Import…
/// and Export….
pub(super) fn packs_row(b: &mut Builder) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    UI.with(|u| *u.borrow_mut() = Rc::downgrade(&cx.ui));
    let caption = said().unwrap_or_else(|| tr(PACKS).to_owned());
    let buttons = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    let import = Button::new(&cx, b.tree(), tr("Import…"), Variant::Secondary)?.describe(&caption);
    let export = Button::new(&cx, b.tree(), tr("Export…"), Variant::Secondary)?.describe(&caption);
    import.set_enabled(!busy())?;
    export.set_enabled(!busy())?;
    import.on_invoke(ask_import);
    export.on_invoke(ask_export);
    b.tree().append(buttons, import.node());
    b.tree().append(buttons, export.node());
    b.live(import);
    b.live(export);
    SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Icon packs"),
        Some(&caption),
        Trailing::Control(buttons),
    )
}

/// Restore all originals' row, its slide at its end.
pub(super) fn restore_row(b: &mut Builder) -> Result<(SettingRow, SlideConfirm)> {
    let cx = Rc::clone(b.cx());
    let slide = SlideConfirm::new(
        &cx,
        b.tree(),
        tr("Restore all originals"),
        tr("Slide to restore"),
        tr("Confirmed"),
    )?
    .describe(tr(RESTORE));
    slide.set_enabled(!busy())?;
    slide.on_confirm(restore_all);
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Restore all originals"),
        Some(tr(RESTORE)),
        Trailing::Control(slide.node()),
    )?;
    // A press on the row beside the slide is refused as a click on it is
    // (`02` §7: the whole row is the pointer's target).
    let shaken = slide.clone();
    row.on_invoke(move || {
        if let Err(e) = shaken.refuse() {
            crate::log::error("icon packs", &e);
        }
    });
    b.live(slide.clone());
    Ok((row, slide))
}

/// Where the apps are read and VANTA's data is: the test place, else
/// this PC; none while the page shows test shortcuts with no test place
/// (never this PC's, `07` P1). Read on the UI thread (the test place is
/// its).
fn place() -> Option<(Folders, PathBuf)> {
    let folders = match super::apps_looks::place() {
        Some((_, folders)) => folders,
        None if super::apps::reads_test_folders() => {
            crate::log::error("icon packs", &"test shortcuts shown, no test place");
            return None;
        }
        None => Folders::this_pc(),
    };
    Some((folders, super::apps_editor::data()?))
}

/// The apps whose icon can change, read now (blocks; with COM): not the
/// list on the page, which is read again after every change.
fn changeable(folders: &Folders) -> Vec<App> {
    crate::app_list::scan(folders)
        .into_iter()
        .filter(|a| a.fixed.is_none())
        .collect()
}

/// Each app by its id and its name.
fn named(apps: &[App]) -> Vec<Named> {
    apps.iter()
        .map(|a| (a.id.clone(), a.name.clone()))
        .collect()
}

/// Runs `work` on a thread of its own, then `then` on the UI thread with
/// what it gave.
fn on_thread<T: Send + 'static>(
    work: impl FnOnce() -> Option<T> + Send + 'static,
    then: impl FnOnce(T) + Send + 'static,
) {
    let Some(poster) = UI
        .with(|u| u.borrow().upgrade())
        .and_then(|ui| ui.poster().ok())
    else {
        return;
    };
    let started = std::thread::Builder::new()
        .name("vanta-icon-pack".into())
        .spawn(move || {
            let _com = crate::desktop_icons::Com::new();
            let got = work();
            poster.post(move || {
                WORKING.with(|w| w.set(false));
                match got {
                    Some(got) => then(got),
                    None => super::apps::rebuild(),
                }
            });
        });
    match started {
        Ok(_) => {
            WORKING.with(|w| w.set(true));
            super::apps::rebuild();
        }
        Err(e) => crate::log::error("icon packs", &e),
    }
}

/// Windows' dialog for icon packs, owned by the settings window.
fn ask<R>(owner: Option<Owner>, title: &str, f: impl FnOnce(FileDialog) -> R) -> R {
    file_dialog::over(owner, |d| {
        f(d.set_title(title)
            .add_filter(file_dialog::kind(tr("Icon packs")), &[EXT]))
    })
}

/// Asks where to save the pack, then saves it.
fn ask_export() {
    let Some((folders, data)) = place() else {
        return;
    };
    let look = super::apps_looks::saved();
    let owner = Owner::clicked();
    let file = format!("{}.{EXT}", tr("My icons"));
    on_thread(
        move || {
            let path = ask(owner, tr("Save the icon pack"), |d| {
                d.set_file_name(&file).save_file()
            })?;
            Some(export(&path, &named(&changeable(&folders)), &data, look))
        },
        say,
    );
}

/// Asks for a pack, then takes it.
fn ask_import() {
    let Some((folders, data)) = place() else {
        return;
    };
    let owner = Owner::clicked();
    on_thread(
        move || {
            let path = ask(owner, tr("Choose an icon pack"), FileDialog::pick_file)?;
            let apps = changeable(&folders);
            Some((import(&path, &named(&apps), &data), apps))
        },
        |(got, apps)| took(got, &apps),
    );
}

/// The pack of `look` and the choices kept in `data`, saved at `path`;
/// what to say.
fn export(path: &Path, named: &[Named], data: &Path, look: AppLook) -> String {
    let pack = app_pack::build(
        &Choices::load(data),
        look,
        named,
        crate::iconify::kept_svg,
        |name| std::fs::read(app_choice::picture_path(data, name)).ok(),
    );
    let mut path = path.to_path_buf();
    if path.extension().is_none() {
        path.set_extension(EXT);
    }
    let bytes = app_pack::to_bytes(&pack);
    // A pack VANTA could not take again is not saved.
    if bytes.len() as u64 > app_pack::MAX_BYTES {
        return tr(
            "The pack is over 32 MB, too big to take again. Use fewer pictures of your own.",
        )
        .to_owned();
    }
    match std::fs::write(&path, bytes) {
        Ok(()) if pack.apps.is_empty() => tr("Saved: the look for every app.").to_owned(),
        Ok(()) => trn(
            "Saved: {} apps in the pack.",
            pack.apps.len() as u64,
            &[&pack.apps.len()],
        ),
        Err(e) => {
            crate::log::error("icon packs", &e);
            tr("The pack couldn't be saved there.").to_owned()
        }
    }
}

/// What reading a pack gave: its look, what it did and the apps whose
/// choice it changed, the choices saved; or why it was not taken.
type Got = std::result::Result<(AppLook, Taken, Vec<String>), Refused>;

/// Reads the pack at `path` and takes its choices for the apps of
/// `named` into those kept in `data` (blocks; with COM).
fn import(path: &Path, named: &[Named], data: &Path) -> Got {
    let small = std::fs::metadata(path).is_ok_and(|m| m.len() <= app_pack::MAX_BYTES);
    let bytes = small
        .then(|| std::fs::read(path).ok())
        .flatten()
        .ok_or(Refused::NotOne)?;
    let pack = app_pack::from_bytes(&bytes)?;
    let mut choices = Choices::load(data);
    let before = choices.clone();
    let taken = app_pack::take(
        &pack,
        named,
        &mut choices,
        crate::iconify::keep_svg,
        |bytes| {
            app_picture::read(&Given::Bytes(bytes.to_vec()))
                .and_then(|picture| app_choice::keep_picture(data, &picture).ok())
        },
    );
    if let Err(e) = choices.save(data) {
        crate::log::error("icon packs", &e);
        return Err(Refused::NotOne);
    }
    let changed = choices
        .0
        .iter()
        .filter(|(id, c)| before.get(id) != Some(c))
        .map(|(id, _)| id.clone())
        .collect();
    Ok((pack.look.clamped(), taken, changed))
}

/// A pack was read (`got`): its look saved and each app it changed put
/// on, with the look for every app when that changed; or why not, said.
fn took(got: Got, apps: &[App]) {
    let (look, taken, changed) = match got {
        Ok(t) => t,
        Err(why) => {
            say(match why {
                Refused::NotOne => tr("That file isn't an icon pack VANTA can read."),
                Refused::Older => tr("That pack is from an older VANTA and can't be read."),
                Refused::Newer => tr("That pack is from a newer VANTA. Update VANTA to use it."),
            }
            .to_owned());
            return;
        }
    };
    let new_look = super::apps_looks::saved() != look;
    let words = taken_words(changed.len(), taken.missing, new_look);
    // A pack that changes nothing puts nothing on.
    if !new_look && changed.is_empty() {
        say(words);
        return;
    }
    SAID.with(|s| *s.borrow_mut() = Some(words));
    super::apps_suggest::forget_batch();
    let every = new_look.then(|| {
        super::apps_looks::keep(look);
        look
    });
    let choices = super::apps_editor::data()
        .map(|d| Choices::load(&d))
        .unwrap_or_default();
    let list = apps
        .iter()
        .filter(|a| changed.contains(&a.id))
        .map(|a| (a.clone(), choices.get(&a.id).cloned(), None))
        .collect();
    let ui = UI.with(|u| u.borrow().clone());
    TAKEN.with(|t| t.set(true));
    super::apps_editor::put_on_every(&ui, every, list);
}

/// What taking a pack did, to say: the apps whose choice it changed,
/// else the look for every app when that changed, else nothing; and how
/// many of its apps are not on this PC.
fn taken_words(dressed: usize, missing: usize, new_look: bool) -> String {
    let mut words = if dressed > 0 {
        trn("Taken: {} apps dressed.", dressed as u64, &[&dressed])
    } else if new_look {
        tr("Taken: the look for every app.").to_owned()
    } else {
        tr("Taken: nothing changed.").to_owned()
    };
    if missing > 0 {
        words.push(' ');
        words.push_str(&crate::i18n::trf("Not on this PC: {}.", &[&missing]));
    }
    words
}

/// Every app shows again what is chosen for it: a backup brought the
/// choices (`07` P8).
pub fn wear_again(ui: &Rc<vanta_ui::Ui>) {
    let (Some((folders, data)), Ok(poster)) = (place(), ui.poster()) else {
        return;
    };
    let started = std::thread::Builder::new()
        .name("vanta-icon-pack".into())
        .spawn(move || {
            let _com = crate::desktop_icons::Com::new();
            let apps = changeable(&folders);
            let choices = Choices::load(&data);
            poster.post(move || {
                let list = apps
                    .into_iter()
                    .filter_map(|a| Some((a.clone(), Some(choices.get(&a.id)?.clone()), None)))
                    .collect();
                if let Some(ui) = vanta_ui::Ui::current() {
                    let look = super::apps_looks::saved();
                    super::apps_editor::put_on_every(&Rc::downgrade(&ui), Some(look), list);
                }
            });
        });
    if let Err(e) = started {
        crate::log::error("icon packs", &e);
    }
}

/// Says `words` in the packs' row.
fn say(words: String) {
    SAID.with(|s| *s.borrow_mut() = Some(words));
    super::apps::rebuild();
}

/// Restore all originals, confirmed: no app keeps a look of its own, the
/// look for every app is Original, and every app's own icon goes back.
fn restore_all() {
    if busy() {
        return;
    }
    let Some(data) = super::apps_editor::data() else {
        return;
    };
    if let Err(e) = Choices::default().save(&data) {
        crate::log::error("icon packs", &e);
        return;
    }
    super::apps_suggest::forget_batch();
    super::apps_editor::forget_missed();
    // What the last pack did is no longer so.
    SAID.with(|s| *s.borrow_mut() = None);
    let mut look = super::apps_looks::saved();
    look.look = Look::Original;
    super::apps_looks::keep(look);
    let ui = UI.with(|u| u.borrow().clone());
    super::apps_editor::put_on_every(&ui, Some(look), Vec::new());
}

/// The pack's file saved at `path` (tests: Windows' dialog is not
/// driven).
pub fn export_to(path: PathBuf) {
    let Some((folders, data)) = place() else {
        return;
    };
    let look = super::apps_looks::saved();
    on_thread(
        move || Some(export(&path, &named(&changeable(&folders)), &data, look)),
        say,
    );
}

/// The pack at `path` taken (tests).
pub fn import_from(path: PathBuf) {
    let Some((folders, data)) = place() else {
        return;
    };
    on_thread(
        move || {
            let apps = changeable(&folders);
            Some((import(&path, &named(&apps), &data), apps))
        },
        |(got, apps)| took(got, &apps),
    );
}

/// What is done for every app at once, after the apps (0.1.0's):
/// suggestions, icon packs and Restore all originals.
pub(super) fn group(b: &mut Builder, column: NodeId) -> Result<()> {
    let suggest = super::apps_suggest::row(b)?;
    let packs = packs_row(b)?;
    let (restore, _) = restore_row(b)?;
    titled(b, column, "All apps", vec![suggest, packs])?;
    // Apart, at the end, as General's "Reset everything" (`02` §5).
    titled(b, column, "Restore all originals", vec![restore])
}

/// A group of `rows` under its heading `title`, at the end of `column`.
fn titled(b: &mut Builder, column: NodeId, title: &str, rows: Vec<SettingRow>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let group = SettingGroup::new(&cx, b.tree(), tr(title), rows)?;
    let holder = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[2])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    let heading = Label::new(&cx, b.tree(), tr(title), Type::BODY_STRONG, TEXT_PRIMARY).heading();
    b.tree().append(holder, heading.node());
    b.still(heading);
    b.tree().append(holder, group.node());
    b.tree().append(column, holder);
    b.live(group);
    Ok(())
}
