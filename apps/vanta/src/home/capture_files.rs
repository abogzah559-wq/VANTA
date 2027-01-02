//! The Capture page's "Files" group (`05` C4): where clips, recordings and
//! screenshots go, how they are named, the kind of file a video is, and
//! how much is kept.
//!
//! Old ones are deleted only where that is asked for, only what VANTA
//! itself saved ([`vanta_capture::shelf`]), and never at once: the page
//! says what goes, and it goes when the next one is saved.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use vanta_capture::film::{self, Form};
use vanta_capture::names::{Naming, What};
use vanta_capture::shelf::{Rules, Shelf, Shot};
use vanta_core::settings::Settings;
use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow};
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use super::capture_control::nearest;
use super::capture_host::Gone;
use super::capture_page::{save, saved, Spots};
use super::health_clean::bytes as size;
use super::weather_pop::{isolated, path_text};
use crate::file_dialog::{self, FileDialog, Owner};
use crate::i18n::{tr, trf, trn};
use crate::lock_ext::LockSafe;
use crate::recorder_host;
use crate::recycle::Binned;
use crate::report::show_folder;

/// The file with the list of what was saved, in VANTA's own folder.
pub const LIST: &str = "saved.txt";

/// The kinds of file: what each is good for.
const FORMS: [(Form, &str, &str); 2] = [
    (
        Form::Mp4,
        "MP4",
        "Plays everywhere: on phones, TVs and in every editor.",
    ),
    (
        Form::Mkv,
        "MKV",
        "For players and editors on a PC; phones and TVs may not play it.",
    ),
];

/// What may be kept: GB and days; 0: all of it.
const GB: [u32; 7] = [0, 10, 25, 50, 100, 250, 500];
const DAYS: [u32; 6] = [0, 7, 14, 30, 90, 365];

/// The minutes after which a recording goes on in another file (`05` C6);
/// 0: never.
const SPLITS: [u32; 5] = [0, 10, 15, 30, 60];

/// A file's date and time, to show how one is named.
const STAMP: &str = "2026-12-24 21-30-05";

/// The folder clips go to when none is chosen, and what every folder's
/// drive is like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    pub videos: PathBuf,
    pub is: There,
}

/// A folder's drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum There {
    /// With this much free, bytes.
    Free(u64),
    /// It is not connected.
    Gone,
}

thread_local! {
    static FAKE: RefCell<Option<Drive>> = const { RefCell::new(None) };
    /// The folders whose drives were asked for since the page was made;
    /// `None`: no answer yet.
    static ASKED: RefCell<HashMap<PathBuf, Option<There>>> = RefCell::default();
}

/// Tests: the drive is this one, and Windows is not asked.
pub fn use_fake(drive: Option<Drive>) {
    FAKE.with(|f| *f.borrow_mut() = drive);
}

/// The drives are asked for again: the page is made anew.
pub(super) fn ask_again() {
    ASKED.with(|a| a.borrow_mut().clear());
}

/// The drive of `folder`, once it is known. It is asked on a thread: one
/// that sleeps, or is on another PC, takes its time. The page is shown
/// again with the answer.
pub(super) fn drive_of(cx: &Context, folder: &Path) -> Option<There> {
    if let Some(fake) = FAKE.with(|f| f.borrow().clone()) {
        return Some(fake.is);
    }
    let known = ASKED.with(|a| a.borrow().get(folder).copied());
    if let Some(known) = known {
        return known;
    }
    ASKED.with(|a| a.borrow_mut().insert(folder.to_path_buf(), None));
    let poster = cx.ui.poster().ok()?;
    let folder = folder.to_path_buf();
    let started = std::thread::Builder::new()
        .name("capture-drive".into())
        .spawn(move || {
            let there = folder.ancestors().find(|f| f.is_dir());
            let is = there.map(|f| film::free(&f.join("a")).map_or(There::Gone, There::Free));
            poster.post(move || {
                let is = is.unwrap_or(There::Gone);
                ASKED.with(|a| a.borrow_mut().insert(folder, Some(is)));
                // The page, and the panel.
                super::capture_page::shown_again();
            });
        });
    if let Err(e) = started {
        crate::log::error("capture page", &e);
    }
    None
}

/// Where clips, recordings and screenshots go.
pub fn folder(s: &Settings) -> Option<PathBuf> {
    let chosen = s.capture_folder.trim();
    if !chosen.is_empty() {
        return Some(PathBuf::from(chosen));
    }
    let fake = FAKE.with(|f| f.borrow().as_ref().map(|d| d.videos.clone()));
    let videos = fake.or_else(|| {
        crate::desktop_icons::known_folder(&windows::Win32::UI::Shell::FOLDERID_Videos)
    });
    videos.map(|v| v.join("VANTA"))
}

/// Shows the folder they go to, or the nearest one over it that is there:
/// nothing may have been saved yet.
pub(super) fn show_there() {
    let folder = folder(&saved());
    let mut all = folder.iter().flat_map(|f| f.ancestors());
    if let Some(there) = all.find(|f| f.is_dir()) {
        show_folder(there);
    }
}

/// How the recorder names its files.
pub fn naming(s: &Settings) -> Naming {
    Naming {
        date_first: s.capture_names == "date",
        what: s.capture_names_kind,
        folders: s.capture_folders,
    }
}

/// The kind of file it makes.
pub fn form(s: &Settings) -> Form {
    Form::parse(&s.capture_container)
}

/// How much of what was saved is kept.
pub fn rules(s: &Settings) -> Rules {
    let some = |n: u32| (n > 0).then_some(n);
    Rules {
        gb: some(s.capture_keep_gb),
        days: some(s.capture_keep_days),
    }
}

/// The group's controls, set again from the settings after each change.
pub struct Controls {
    cx: Rc<Context>,
    folder: SettingRow,
    open: Button,
    form: (SettingRow, Segmented),
    names: (SettingRow, Segmented),
    what: (SettingRow, Toggle),
    folders: (SettingRow, Toggle),
    split: (SettingRow, Select),
    gb: (SettingRow, Select),
    days: (SettingRow, Select),
}

impl Controls {
    pub fn show(&self, s: &Settings) -> Result<()> {
        let folder = folder(s);
        let drive = folder.as_deref().and_then(|f| drive_of(&self.cx, f));
        let place = folder.map(|f| path_text(&f));
        let place = place.unwrap_or_default();
        let says = match drive {
            Some(There::Free(free)) => trf("{}, with {} free.", &[&place, &size(free)]),
            _ => place,
        };
        self.folder.set_text(tr("Folder"), Some(&says))?;
        self.open.set_enabled(drive != Some(There::Gone))?;
        let text = match drive {
            Some(There::Gone) => Some(
                tr("Its drive isn't connected. Nothing can be saved until it is, or until you choose another folder.")
                    .to_owned(),
            ),
            Some(There::Free(free)) if free < film::LEAST_FREE => {
                let least = trf("{} GB", &[&(film::LEAST_FREE >> 30)]);
                Some(trf(
                    "Too little to record to: {} are always left free.",
                    &[&least],
                ))
            }
            _ => None,
        };
        let note = text.map(|text| Note {
            level: Level::Warn,
            text,
        });
        // The recorder that keeps the last moments goes on as it was begun.
        let waits = recorder_host::status().waits.then(|| Note {
            level: Level::Info,
            text: tr("The instant replay that runs saves clips as before this change. It starts again with the change once you save all it has, or begin a recording.")
                .to_owned(),
        });
        self.warn(&self.folder, note.or(waits));

        let form = form(s);
        let i = FORMS.iter().position(|(f, ..)| *f == form).unwrap_or(0);
        let (row, kinds) = &self.form;
        kinds.select(i)?;
        row.set_text(tr("Video files"), Some(tr(FORMS[i].2)))?;

        let naming = naming(s);
        let (row, first) = &self.names;
        first.select(usize::from(naming.date_first))?;
        let name = naming.name("Game", STAMP, What::Clip);
        let name = isolated(&format!("{name}.{}", form.word()));
        let name = trf("For example: {}", &[&name]);
        row.set_text(tr("File names"), Some(&name))?;
        self.what.1.set_on(naming.what)?;
        self.folders.1.set_on(naming.folders)?;
        let says = if naming.folders {
            "Each game's videos and pictures are together."
        } else {
            "All videos and pictures are in the one folder."
        };
        let (row, _) = &self.folders;
        row.set_text(tr("A folder for each game"), Some(tr(says)))?;
        let (row, select) = &self.split;
        let i = nearest(&SPLITS, s.capture_split);
        select.set_chosen(Some(i))?;
        let says = if i == 0 {
            "A recording is one file, however long it is."
        } else {
            "It goes on in another file, and nothing is lost between the two."
        };
        row.set_text(tr("Split long recordings"), Some(tr(says)))?;

        let rules = rules(s);
        let shelf = shelf();
        let (row, most) = &self.gb;
        most.set_chosen(GB.iter().position(|n| *n == s.capture_keep_gb))?;
        let by_size = Rules {
            days: None,
            ..rules
        };
        row.set_text(
            tr("Keep at most"),
            Some(tr(kept(by_size, "Nothing is deleted for its size."))),
        )?;
        self.warn(row, goes(&shelf, by_size));
        let (row, long) = &self.days;
        long.set_chosen(DAYS.iter().position(|n| *n == s.capture_keep_days))?;
        let by_age = Rules { gb: None, ..rules };
        row.set_text(
            tr("Keep for"),
            Some(tr(kept(by_age, "Nothing is deleted for its age."))),
        )?;
        self.warn(row, goes(&shelf, by_age));
        Ok(())
    }

    fn warn(&self, row: &SettingRow, note: Option<Note>) {
        warn(&self.cx, row, note);
    }
}

/// `row` says `note` under it from now on.
pub(super) fn warn(cx: &Rc<Context>, row: &SettingRow, note: Option<Note>) {
    let row = row.clone();
    cx.change_tree(move |tree| {
        if let Err(e) = row.set_note(tree, note, false) {
            crate::log::error("capture page", &e);
        }
    });
}

fn shelf() -> Shelf {
    let dir = vanta_core::paths::data_dir().unwrap_or_default();
    Shelf::open(&dir.join(LIST))
}

/// The list is read and written by one at a time.
static ONE: Mutex<()> = Mutex::new(());

/// All that was saved, the oldest first, there or not.
pub(super) fn listed() -> Vec<Shot> {
    let _one = ONE.lock_safe();
    shelf().shots().to_vec()
}

/// What a file is; a clip when it is not on the list.
pub(super) fn kind_of(path: &Path) -> What {
    let all = listed();
    let known = all.iter().find(|s| s.path == path);
    known.map_or(What::Clip, |s| s.what)
}

/// A favourite is never deleted by itself.
pub(super) fn set_favourite(path: &Path, on: bool) -> std::io::Result<()> {
    let _one = ONE.lock_safe();
    shelf().set_favourite(path, on)
}

/// Moves these files to the Recycle Bin, and says which went.
pub(super) fn take_off(files: &[PathBuf]) -> Gone {
    take_off_with(files, crate::recycle::recycle)
}

fn take_off_with(files: &[PathBuf], recycle: impl Fn(&Path) -> Result<Option<Binned>>) -> Gone {
    let _leaving = super::capture_frames::leave(files);
    let _one = ONE.lock_safe();
    let shots = shelf().shots().to_vec();
    let mut gone = Gone::default();
    for file in files {
        match recycle(file) {
            Ok(binned) => {
                gone.for_good += usize::from(binned.is_none());
                gone.files.extend(binned);
                gone.shots
                    .extend(shots.iter().find(|s| s.path == *file).cloned());
            }
            // It was moved or deleted already: there is nothing to do, and
            // nothing went wrong.
            Err(_) if matches!(file.try_exists(), Ok(false)) => {}
            Err(e) => {
                crate::log::error("capture", &e);
                gone.left += 1;
            }
        }
    }
    gone
}

/// They came out of the bin: they are on the list as they were.
pub(super) fn put_back(shots: &[Shot]) {
    let _one = ONE.lock_safe();
    let mut shelf = shelf();
    for shot in shots.iter().filter(|s| s.path.is_file()) {
        if let Err(e) = shelf.put_back(shot.clone()) {
            crate::log::error("capture", &e);
        }
    }
}

/// Puts `path`, which was just saved, on the list, and deletes what is
/// kept no longer with it there. From any thread.
pub fn keep_on_list(path: &Path, what: What, rules: Rules) -> std::io::Result<()> {
    let _one = ONE.lock_safe();
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map(|d| d.as_secs()).unwrap_or_default();
    let mut shelf = shelf();
    shelf.add(path, what, now)?;
    shelf.tidy(rules, now).map(|_| ())
}

/// What one of the two rules means; `none`: it is off.
fn kept(rules: Rules, none: &'static str) -> &'static str {
    if rules == Rules::default() {
        none
    } else {
        "The oldest are deleted for good after that. Favourites stay."
    }
}

/// What it deletes with the next file, if anything.
fn goes(shelf: &Shelf, rules: Rules) -> Option<Note> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let over = shelf.over(rules, now.map(|d| d.as_secs()).unwrap_or_default());
    let n = over.len() as u64;
    let bytes = over.iter().map(|s| s.size).sum();
    (n > 0).then(|| Note {
        level: Level::Warn,
        text: trn(
            "{} files, {} in all, are deleted for good when the next is saved.",
            n,
            &[&n, &size(bytes)],
        ),
    })
}

/// The group, at the end of `column`.
pub(super) fn build(b: &mut Builder, column: NodeId, spots: &mut Spots) -> Result<Controls> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();

    let change = Button::new(&cx, b.tree(), tr("Choose…"), Variant::Secondary)?
        .named(&trf("{}, {}", &[&tr("Choose…"), &tr("Folder")]));
    change.on_invoke({
        let ui = Rc::downgrade(&cx.ui);
        move || {
            if let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) {
                ask_folder(poster);
            }
        }
    });
    let open = Button::new(&cx, b.tree(), tr("Open"), Variant::Ghost)?
        .named(&trf("{}, {}", &[&tr("Open"), &tr("Folder")]));
    open.on_invoke(show_there);
    let folder_row = spots.row(b, "Folder", change.node())?;
    let folder_row = folder_row.beside(b.tree(), open.node());
    let folder_row = folder_row.noted(b.tree(), None)?;

    let words = FORMS.map(|(_, name, _)| name);
    let form = Segmented::new(&cx, b.tree(), tr("Video files"), &words, 0)?;
    form.on_change(|i| save(|s| s.capture_container = FORMS[i].0.word().into()));
    let form = (spots.row(b, "Video files", form.node())?, form);

    let words = [tr("Game first"), tr("Date first")];
    let names = Segmented::new(&cx, b.tree(), tr("File names"), &words, 0)?;
    names.on_change(|i| save(|s| s.capture_names = ["app", "date"][i].into()));
    let names = (spots.row(b, "File names", names.node())?, names);

    let words = [What::Clip, What::Recording, What::Screenshot].map(What::word);
    let says = trf(
        "“{}”, “{}” or “{}” at the end of it.",
        &[&words[0], &words[1], &words[2]],
    );
    let what = spots.switch(b, "Add the type to the name", &says)?;
    what.1.on_change(|on| save(|s| s.capture_names_kind = on));
    let folders = spots.switch(b, "A folder for each game", " ")?;
    folders.1.on_change(|on| save(|s| s.capture_folders = on));

    let words = SPLITS.map(|n| match n {
        0 => tr("Never").to_owned(),
        n => trn("Every {} minutes", n.into(), &[&n]),
    });
    let title = tr("Split long recordings");
    let split = Select::new(&cx, &layer, b.tree(), title, &words, None)?;
    split.on_change(|i| save(|s| s.capture_split = SPLITS[i]));
    let split = (spots.row(b, "Split long recordings", split.node())?, split);

    let none = || tr("No limit").to_owned();
    let words = GB.map(|n| match n {
        0 => none(),
        n => trf("{} GB", &[&n]),
    });
    let gb = Select::new(&cx, &layer, b.tree(), tr("Keep at most"), &words, None)?;
    gb.on_change(|i| save(|s| s.capture_keep_gb = GB[i]));
    let gb_row = spots.row(b, "Keep at most", gb.node())?;
    let gb = (gb_row.noted(b.tree(), None)?, gb);
    let words = DAYS.map(|n| match n {
        0 => none(),
        n => trn("{} days", n.into(), &[&n]),
    });
    let days = Select::new(&cx, &layer, b.tree(), tr("Keep for"), &words, None)?;
    days.on_change(|i| save(|s| s.capture_keep_days = DAYS[i]));
    let days_row = spots.row(b, "Keep for", days.node())?;
    let days = (days_row.noted(b.tree(), None)?, days);

    let rows = vec![
        folder_row.clone(),
        form.0.clone(),
        names.0.clone(),
        what.0.clone(),
        folders.0.clone(),
        split.0.clone(),
        gb.0.clone(),
        days.0.clone(),
    ];
    let group = SettingGroup::new(&cx, b.tree(), tr("Files"), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    b.live(open.clone());
    b.live(change);
    b.live(form.1.clone());
    b.live(names.1.clone());
    b.live(split.1.clone());
    b.live(gb.1.clone());
    b.live(days.1.clone());
    Ok(Controls {
        cx,
        folder: folder_row,
        open,
        form,
        names,
        what,
        folders,
        split,
        gb,
        days,
    })
}

/// Asks for the folder, on a thread of its own (the dialog waits until it
/// is closed).
fn ask_folder(poster: vanta_ui::Poster) {
    let now = folder(&saved());
    pick_folder(
        poster,
        tr("Folder for clips and recordings"),
        now,
        set_folder,
    );
}

/// Asks for a folder, from `now` on; `chosen` gets it on the UI thread.
pub(super) fn pick_folder(
    poster: vanta_ui::Poster,
    title: &'static str,
    now: Option<PathBuf>,
    chosen: fn(&Path),
) {
    let owner = Owner::clicked();
    let started = std::thread::Builder::new()
        .name("capture-folder".into())
        .spawn(move || {
            let ask = |d: FileDialog| {
                let d = d.set_title(title);
                match now
                    .as_deref()
                    .and_then(|f| f.ancestors().find(|f| f.is_dir()))
                {
                    Some(there) => d.set_directory(there).pick_folder(),
                    None => d.pick_folder(),
                }
            };
            if let Some(path) = file_dialog::over(owner, ask) {
                poster.post(move || chosen(&path));
            }
        });
    if let Err(e) = started {
        crate::log::error("capture page", &e);
    }
}

/// Clips, recordings and screenshots go to `path` from now on.
pub fn set_folder(path: &Path) {
    save(|s| s.capture_folder = path.to_string_lossy().into_owned());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One of several that something had open took the way back for the
    /// others with it.
    #[test]
    fn what_went_is_told_beside_what_could_not() {
        let dir = std::env::temp_dir().join(format!("vanta-take-off-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let open = dir.join("open.mp4");
        std::fs::write(&open, b"x").unwrap();
        let files = ["a.mp4".into(), open, "usb.mp4".into()];
        let gone = take_off_with(&files, |file| match file.to_str() {
            Some("a.mp4") => Ok(Some(Binned {
                was: file.to_path_buf(),
                now: "$R1.mp4".into(),
            })),
            Some("usb.mp4") => Ok(None),
            _ => Err(windows::Win32::Foundation::E_ABORT.into()),
        });
        assert_eq!(gone.files.len(), 1);
        assert_eq!((gone.for_good, gone.left), (1, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A recording that File Explorer had deleted: deleting it from its
    /// toast was an error in the log and "Another program may have it open".
    #[test]
    fn a_file_that_is_gone_already_is_no_error() {
        let away = std::env::temp_dir().join("vanta-never-there.mp4");
        assert_eq!(take_off(&[away]), Gone::default());
    }

    #[test]
    fn the_settings_say_how_files_are_named_and_kept() {
        let mut s = Settings::default();
        assert_eq!((form(&s), naming(&s)), (Form::Mp4, Naming::default()));
        // Nothing is ever deleted unless that is asked for.
        assert_eq!(rules(&s), Rules::default());
        s.capture_container = "mkv".into();
        s.capture_names = "date".into();
        s.capture_names_kind = false;
        s.capture_folders = false;
        s.capture_keep_gb = 50;
        s.capture_keep_days = 30;
        assert_eq!(form(&s), Form::Mkv);
        let name = naming(&s).name("Game", STAMP, What::Clip);
        assert_eq!(name, format!("{STAMP} Game"));
        assert!(!naming(&s).folders);
        let some = Rules {
            gb: Some(50),
            days: Some(30),
        };
        assert_eq!(rules(&s), some);
        // Words nobody knows are the first ones.
        s.capture_container = "avi".into();
        assert_eq!(form(&s), Form::Mp4);
        s.capture_folder = r" D:\Clips ".into();
        assert_eq!(folder(&s), Some(PathBuf::from(r"D:\Clips")));
    }
}
