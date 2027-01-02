//! What the app does for the recorder (`05` C5): what the settings ask of
//! it, the keys that tell it something, and what the user is told of it.
//!
//! [`crate::recorder_host`] runs the recorder on a thread of its own, which
//! calls here. A file that was saved goes on the list of files first
//! ([`super::capture_files`]); then Windows is asked for its picture, and
//! the app's thread is woken for the toast.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use vanta_capture::codec::Able;
use vanta_capture::names::{self, What};
use vanta_capture::proof::Fault;
use vanta_capture::protocol::{Event, Keep, Options, Trim, MIN_SECS};
use vanta_capture::shelf::Shot;
use vanta_capture::shot::LIGHT;
use vanta_capture::sound::Voice;
use vanta_capture::source::{Area, Source};
use vanta_core::settings::{ScreenPart, Settings};
use vanta_core::shortcut::Action;
use vanta_ui::icon::Icon;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::picture::Pixels;
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::Message;
use windows::core::Result;

use super::capture_inside;
use super::health_clean::bytes as size;
use super::{alert_watch, capture_apps, capture_control, capture_files, capture_shots};
use super::{capture_gallery, capture_over, capture_page, capture_panel, capture_part};
use super::{capture_quiet, capture_replay, capture_signs, capture_sound, capture_sources};
use super::{capture_video, toasts};
use crate::i18n::{tr, trf};
use crate::lock_ext::LockSafe;
use crate::recorder::{Ask, Shown, State, When, Wish};
use crate::recorder_host::{self, Hooks};
use crate::recycle::Binned;

/// What a key does.
pub enum Press {
    /// Tells the recorder.
    Ask(Ask),
    /// Has a part of the screen drawn, for a picture of it.
    Part,
    /// Opens the panel, or closes it.
    Panel,
    /// Opens the gallery, brings it to the front, or closes it there.
    Gallery,
}

/// The keys, each with the number it is held with.
pub const KEYS: [(Action, i32, Press); 14] = [
    (Action::SaveReplay, 10, Press::Ask(Ask::Save(None))),
    (Action::SaveHalfMinute, 11, Press::Ask(Ask::Save(Some(30)))),
    (Action::SaveMinute, 12, Press::Ask(Ask::Save(Some(60)))),
    (
        Action::SaveFiveMinutes,
        13,
        Press::Ask(Ask::Save(Some(300))),
    ),
    (Action::RecordVideo, 14, Press::Ask(Ask::Record)),
    (Action::MutePc, 15, Press::Ask(Ask::Mute(Voice::Pc))),
    (Action::MuteVoice, 16, Press::Ask(Ask::Mute(Voice::Mic))),
    (Action::Screenshot, 17, Press::Ask(Ask::Screenshot)),
    (Action::ScreenshotPart, 18, Press::Part),
    (Action::ScreenshotWindow, 19, Press::Ask(Ask::ShotOfWindow)),
    (Action::HoldRecording, 20, Press::Ask(Ask::Hold)),
    (Action::MarkRecording, 21, Press::Ask(Ask::Mark)),
    (Action::CapturePanel, 22, Press::Panel),
    (Action::Gallery, 23, Press::Gallery),
];

/// The recordings that are not finished, in VANTA's own folder.
const OPEN: &str = "being recorded.txt";

/// A saved video's picture, pixels across at least; and how long its toast
/// waits for it.
const PICTURE: i32 = 256;
const PICTURE_WAITS: Duration = Duration::from_secs(2);

/// The number `action`'s shortcut is held with, for one of these.
pub fn key_of(action: Action) -> Option<i32> {
    KEYS.iter().find(|k| k.0 == action).map(|k| k.1)
}

/// The shortcut `id` was pressed; false for one that is not of these. `ui`
/// is made only for one that shows something.
pub fn shortcut(id: i32, ui: &dyn Fn() -> Result<Rc<Ui>>) -> Result<bool> {
    let Some((_, _, press)) = KEYS.into_iter().find(|k| k.1 == id) else {
        return Ok(false);
    };
    // What was captured before can still be looked at.
    if !matches!(press, Press::Gallery) && super::parts::no_capture() {
        return Ok(true);
    }
    match press {
        Press::Ask(ask) => {
            recorder_host::ask(ask);
        }
        Press::Part => {
            let _ui = ui()?;
            capture_part::open_for_a_picture(|part| {
                if let Some(part) = part {
                    recorder_host::ask(Ask::ShotOf(source_of(&part)));
                }
            })?;
        }
        Press::Panel => {
            let _ui = ui()?;
            capture_panel::toggle()?;
        }
        Press::Gallery => {
            let _ui = ui()?;
            capture_gallery::toggle()?;
        }
    }
    Ok(true)
}

/// The part of a screen that was drawn, as the recorder has it.
fn source_of(part: &ScreenPart) -> Source {
    let (screen, area) = placed(part);
    Source::Part { screen, area }
}

/// The screen it is on, and where on it.
pub(super) fn placed(part: &ScreenPart) -> (String, Area) {
    let area = Area::new(part.x, part.y, part.w, part.h);
    (part.screen.clone(), area)
}

/// What the settings ask of the recorder on a card with these encoders.
pub fn wish(s: &Settings, has: &[Able]) -> Wish {
    let folder = capture_files::folder(s);
    let own = vanta_core::paths::local_dir().unwrap_or_default();
    let replay = s.capture_replay;
    // For one recording nothing is kept but the moments it begins with.
    let (seconds, keep, buffer) = if replay {
        let folder = capture_replay::folder(s);
        (capture_replay::seconds(s), capture_replay::keep(s), folder)
    } else {
        (MIN_SECS, Keep::Memory, None)
    };
    Wish {
        replay,
        when: match s.capture_when.as_str() {
            capture_replay::ONLY_IN_APPS => When::Apps,
            capture_replay::ALWAYS => When::Always,
            _ => When::Games,
        },
        apps: s
            .capture_apps
            .iter()
            .map(|p| capture_apps::file_of(p))
            .collect(),
        records: capture_control::apps(s)
            .iter()
            .map(|p| capture_apps::file_of(p))
            .collect(),
        countdown: s.capture_countdown,
        options: Options {
            video: capture_video::wanted(s, has),
            seconds,
            listen: capture_sound::listen(s),
            mic: s.capture_mic,
            gains: [s.capture_volume, s.capture_mic_volume],
            apart: s.capture_apart,
            cursor: s.capture_cursor,
            enter: capture_inside::games(s),
            over: capture_over::over(s),
            folder: folder.unwrap_or_else(|| own.join("captures")),
            names: capture_files::naming(s),
            form: capture_files::form(s),
            split: s.capture_split,
            shots: capture_shots::shots(s),
            open: vanta_core::paths::data_dir().map(|d| d.join(OPEN)),
            buffer,
            keep,
            memory_mb: capture_replay::memory(s),
            ..Options::default()
        },
    }
}

/// A file the toast is about.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Saved {
    pub path: PathBuf,
    pub bytes: u64,
    pub picture: Option<Pixels>,
}

/// What there is to tell.
#[derive(Debug, Clone, PartialEq)]
pub enum Told {
    /// The recorder's news that tells of no file.
    Of(Shown),
    /// A clip, a recording or a screenshot.
    Saved(What, Saved),
    /// A recording that a crash had cut off.
    Mended(Saved),
    /// It could not be saved, for the folder's drive is not connected.
    Away,
    /// The files are in the Recycle Bin, and may come back.
    Deleted(Box<Gone>),
    /// They could not be moved there.
    NotDeleted,
    /// The file was moved or deleted since.
    Missing,
    /// They are back where they were, or could not come back.
    Back(bool),
    /// Files were copied, or another program has the clipboard.
    Copied(bool),
    /// A report on a video that is not right was.
    Reported,
    /// A part of a video is in a file of its own; false: it begins a little
    /// before the moment asked for.
    Trimmed(Saved, bool),
    NotTrimmed,
}

/// What was deleted: the files in the bin, and what the list said of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Gone {
    pub files: Vec<Binned>,
    pub shots: Vec<Shot>,
    /// So many are gone for good: their drive has no bin.
    pub for_good: usize,
    /// So many could not be deleted.
    pub left: usize,
}

impl Gone {
    /// What there is to say of it: nothing of files that were not there any
    /// more, which is what was asked for.
    fn told(self) -> Option<Told> {
        if !self.files.is_empty() || self.for_good > 0 {
            Some(Told::Deleted(Box::new(self)))
        } else {
            (self.left > 0).then_some(Told::NotDeleted)
        }
    }
}

/// What waits for the app's thread.
static NEWS: Mutex<Vec<Told>> = Mutex::new(Vec::new());
/// The status is another: the page says so.
static CHANGED: AtomicBool = AtomicBool::new(false);
/// The list of what was saved is another: the gallery shows it.
static LISTED: AtomicBool = AtomicBool::new(false);
static WAKE: Mutex<Option<Arc<dyn Fn() + Send + Sync>>> = Mutex::new(None);

fn wake() {
    let wake = WAKE.lock_safe().clone();
    if let Some(wake) = wake {
        wake();
    }
}

fn tell(told: Told) {
    NEWS.lock_safe().push(told);
    wake();
}

fn saved() -> Settings {
    capture_page::saved()
}

/// Starts the recorder's thread; `wakes` has the app call [`arrived`].
pub fn start(wakes: Box<dyn Fn() + Send + Sync>) {
    capture_quiet::start();
    *WAKE.lock_safe() = Some(wakes.into());
    recorder_host::start(Hooks {
        wish: Box::new(|has| wish(&saved(), has)),
        pin: Box::new(capture_sources::pin),
        shown: Arc::new(shown),
        changed: Box::new(|| {
            CHANGED.store(true, Ordering::Relaxed);
            wake();
        }),
    });
}

/// The file an event tells of, and what it is.
fn file_of(event: &Event) -> Option<(&Path, What)> {
    match event {
        Event::Saved(p) => Some((p, What::Clip)),
        Event::RecordingPart(p) | Event::RecordingSaved(p) | Event::Mended(p) => {
            Some((p, What::Recording))
        }
        Event::Screenshot(p) => Some((p, What::Screenshot)),
        _ => None,
    }
}

/// The recorder's thread says this. What takes a while is done on another.
fn shown(what: Shown) {
    let Shown::Said(event) = &what else {
        return tell(Told::Of(what));
    };
    if let Some((path, kind)) = file_of(event) {
        // At once: VANTA may be about to end.
        let rules = capture_files::rules(&saved());
        for path in both(path) {
            if let Err(e) = capture_files::keep_on_list(&path, kind, rules) {
                crate::log::error("capture", &e);
            }
        }
        LISTED.store(true, Ordering::Relaxed);
        wake();
    }
    // The recording goes on: there is nothing to say yet.
    if matches!(event, Event::RecordingPart(_)) {
        return;
    }
    let event = event.clone();
    let started = std::thread::Builder::new()
        .name("capture-tells".into())
        .spawn(move || tell(looked_at(event)));
    if let Err(e) = started {
        crate::log::error("capture", &e);
        tell(Told::Of(what));
    }
}

/// A file, and the one beside it that has an HDR screenshot's light.
fn both(path: &Path) -> Vec<PathBuf> {
    let light = path.with_extension(LIGHT);
    let mut both = vec![path.to_path_buf()];
    both.extend((light != path && light.is_file()).then_some(light));
    both
}

/// The file as its toast shows it.
fn seen(path: &Path) -> Saved {
    let bytes = std::fs::metadata(path).map(|m| m.len());
    Saved {
        path: path.to_path_buf(),
        bytes: bytes.unwrap_or_default(),
        picture: picture_of(path),
    }
}

/// What is wrong with a video, in the words of its toast; the first that is
/// explains the others.
fn wrong(faults: &[Fault]) -> &'static str {
    match faults.first() {
        Some(Fault::Long) => "It is longer than you chose.",
        Some(Fault::Times) => "Pictures are out of order.",
        Some(Fault::Black) => "Its picture is black.",
        Some(Fault::Shut) | None => "Windows can't show it all.",
    }
}

/// The report on a video that is not right, for who is to find out why: no
/// name of a file or of a person is in it.
fn report(faults: &[Fault], lines: &[String]) -> String {
    let windows = vanta_core::os::caps::Windows::this();
    let mut all = vec![
        format!(
            "VANTA {}, Windows {}.{}",
            env!("CARGO_PKG_VERSION"),
            windows.build,
            windows.revision
        ),
        format!(
            "A saved video is not right: {}",
            faults
                .iter()
                .map(|f| f.word())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    ];
    all.extend_from_slice(lines);
    all.join("\r\n")
}

/// `event` with what the drive says of it.
fn looked_at(event: Event) -> Told {
    if let Event::Wrong(_, faults, lines) = &event {
        crate::log::error("capture", &report(faults, lines).replace("\r\n", "; "));
    }
    if let Some((path, kind)) = file_of(&event) {
        let saved = seen(path);
        return match event {
            Event::Mended(_) => Told::Mended(saved),
            _ => Told::Saved(kind, saved),
        };
    }
    let refused = matches!(&event, Event::Error(e) if not_saved(e).is_some());
    let folder = capture_files::folder(&saved());
    if refused && !folder.is_some_and(|f| f.ancestors().any(Path::is_dir)) {
        return Told::Away;
    }
    Told::Of(Shown::Said(event))
}

/// Windows' own picture of a file. One it takes too long for is left.
fn picture_of(path: &Path) -> Option<Pixels> {
    let (to, from) = mpsc::channel();
    let path = path.to_path_buf();
    let asks = std::thread::Builder::new().name("capture-picture".into());
    asks.spawn(move || to.send(crate::thumbnail::of(&path, PICTURE)))
        .ok()?;
    let (mut rgba, width, height) = from.recv_timeout(PICTURE_WAITS).ok().flatten()?;
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some(Pixels {
        width,
        height,
        bgra: rgba,
    })
}

/// What was not saved, by the recorder's words for an error.
fn not_saved(error: &str) -> Option<&'static str> {
    match error.split(':').next().unwrap_or_default() {
        "save" => Some("The clip wasn't saved"),
        "recording" => Some("The recording wasn't saved"),
        "screenshot" => Some("The screenshot wasn't saved"),
        _ => None,
    }
}

/// What a toast's button does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Open(PathBuf),
    /// In the gallery's player, ready to be cut.
    Trim(PathBuf),
    /// To the Recycle Bin.
    Delete(PathBuf),
    /// Out of it again.
    Undo(Box<Gone>),
    /// The instant replay, on.
    Replay,
    /// This text, on the clipboard.
    Report(String),
    /// The Capture page's Folder.
    Folder,
}

impl Act {
    fn label(&self) -> &'static str {
        match self {
            Self::Open(_) => tr("Open"),
            Self::Trim(_) => tr("Trim"),
            Self::Undo(_) => tr("Undo"),
            Self::Delete(_) => tr("Delete"),
            Self::Replay => tr("Turn on"),
            Self::Report(_) => tr("Copy report"),
            Self::Folder => tr("Change"),
        }
    }

    fn run(self) {
        match self {
            Self::Open(path) => {
                if still_there(&path) {
                    crate::report::open_file(&path);
                }
            }
            Self::Trim(path) if !still_there(&path) => {}
            Self::Trim(path) => {
                if let Err(e) = capture_gallery::open(Some((&path, true))) {
                    crate::log::error("capture", &e);
                }
            }
            Self::Delete(path) => delete(vec![path]),
            Self::Undo(gone) => aside("capture-undo", move || {
                let back = put_back(&gone);
                listed_again();
                tell(Told::Back(back));
            }),
            Self::Replay => capture_page::save(|s| s.capture_replay = true),
            Self::Report(text) => aside("capture-report", move || {
                tell(if crate::widgets::clipboard::copy_text(&text) {
                    Told::Reported
                } else {
                    Told::Copied(false)
                });
            }),
            Self::Folder => {
                let shown = super::App::running().map(|a| a.show_option("Folder", "Capture"));
                if let Some(Err(e)) = shown {
                    crate::log::error("capture", &e);
                }
            }
        }
    }
}

/// Does what takes a while on a thread of its own.
fn aside(name: &str, does: impl FnOnce() + Send + 'static) {
    let started = std::thread::Builder::new().name(name.into()).spawn(does);
    if let Err(e) = started {
        crate::log::error("capture", &e);
    }
}

/// The list is another: whoever shows it reads it again.
fn listed_again() {
    LISTED.store(true, Ordering::Relaxed);
    wake();
}

/// Whether `file` is where it was saved. Says so when it was moved or
/// deleted since, and whoever shows it drops it.
pub(super) fn still_there(file: &Path) -> bool {
    let is = file.is_file();
    if !is {
        listed_again();
        tell(Told::Missing);
    }
    is
}

/// Moves these files to the Recycle Bin, each with the one beside it, and
/// says so.
pub(super) fn delete(files: Vec<PathBuf>) {
    aside("capture-delete", move || {
        let files: Vec<PathBuf> = files.iter().flat_map(|p| both(p)).collect();
        let gone = capture_files::take_off(&files);
        listed_again();
        if let Some(told) = gone.told() {
            tell(told);
        }
    });
}

/// Puts what was deleted back, and on the list again.
fn put_back(gone: &Gone) -> bool {
    let mut all = true;
    for file in &gone.files {
        if let Err(e) = file.restore() {
            crate::log::error("capture", &e);
            all = false;
        }
    }
    capture_files::put_back(&gone.shots);
    all
}

/// One part is made at a time: its name is free until its file is there.
static TRIMS: Mutex<()> = Mutex::new(());

/// Puts what is between two moments of a video (100 ns from its start) in
/// a file of its own beside it, and says so.
pub(super) fn trim(file: PathBuf, (from, until): (i64, i64), exact: bool) {
    aside("capture-trim", move || {
        let _one = TRIMS.lock_safe();
        let ask = Trim {
            to: names::beside(&file),
            file,
            from,
            until,
            exact,
        };
        let made = match recorder_host::trim(&ask) {
            Ok(made) => made,
            Err(e) => {
                crate::log::error("a trim", &e);
                return tell(Told::NotTrimmed);
            }
        };
        let kind = capture_files::kind_of(&ask.file);
        let rules = capture_files::rules(&saved());
        if let Err(e) = capture_files::keep_on_list(&ask.to, kind, rules) {
            crate::log::error("capture", &e);
        }
        listed_again();
        tell(Told::Trimmed(seen(&ask.to), made || !exact));
    });
}

/// Puts these files on the clipboard, as File Explorer copies them.
pub(super) fn copy(files: Vec<PathBuf>) {
    aside("capture-copy", move || {
        tell(Told::Copied(crate::copy_files::copy(&files)));
    });
}

/// The toast that says `told`, with what its buttons do; none for what is
/// not worth one. With the notices off, only what went wrong is said.
pub fn message(told: &Told, s: &Settings) -> Option<(Message, Vec<Act>)> {
    let warn = |title: &str, line: &str| {
        Message::new(Icon::TriangleExclamationPoint, tr(title), tr(line)).tone(Tone::Warn)
    };
    let plain =
        |icon, title: &str, line: String| Some((Message::new(icon, tr(title), line), vec![]));
    let trims = matches!(
        told,
        Told::Saved(What::Clip | What::Recording, _) | Told::Mended(_)
    );
    let file = |icon, title: &str, file: &Saved| {
        let folder = file.path.parent().and_then(Path::file_name);
        let folder = folder.unwrap_or_default().to_string_lossy();
        let line = trf("{} in “{}”.", &[&size(file.bytes), &folder]);
        let picture = file.picture.clone().map(Rc::new);
        let message = Message::new(icon, tr(title), line).picture(picture);
        let mut acts = vec![Act::Open(file.path.clone()), Act::Delete(file.path.clone())];
        if trims {
            acts.insert(1, Act::Trim(file.path.clone()));
        }
        Some((message, acts))
    };
    let quiet = !s.capture_notices;
    let (message, acts) = match told {
        Told::Saved(..) | Told::Mended(_) if quiet => None,
        Told::Saved(What::Clip, f) => file(Icon::Video, "Clip saved", f),
        Told::Saved(What::Recording, f) => file(Icon::Video, "Recording saved", f),
        Told::Saved(What::Screenshot, f) => file(Icon::Camera, "Screenshot saved", f),
        Told::Mended(f) => file(Icon::Video, "Recording recovered", f),
        Told::Away => Some((
            warn("Nothing was saved", "The drive isn't connected."),
            vec![Act::Folder],
        )),
        Told::Trimmed(f, true) => file(Icon::Scissors, "The part is saved", f),
        Told::Trimmed(f, false) => {
            let line = tr("Begins a bit earlier.");
            let picture = f.picture.clone().map(Rc::new);
            let title = tr("The part is saved");
            let message = Message::new(Icon::Scissors, title, line).picture(picture);
            Some((message, vec![Act::Open(f.path.clone())]))
        }
        Told::NotTrimmed => Some((
            warn(
                "The part wasn't saved",
                "Something went wrong. Try once more.",
            ),
            vec![],
        )),
        // The way back is always offered.
        Told::Deleted(gone) => {
            let message = if gone.left > 0 {
                let line = "An app may have them open.";
                warn("Some weren't deleted", line)
            } else if gone.for_good > 0 {
                let line = tr("The drive has no Recycle Bin.");
                Message::new(Icon::Trash, tr("Deleted for good"), line)
            } else {
                let line = tr("It is in the Recycle Bin.");
                Message::new(Icon::Trash, tr("Deleted"), line)
            };
            let undo = (!gone.files.is_empty()).then(|| Act::Undo(gone.clone()));
            Some((message, undo.into_iter().collect()))
        }
        Told::NotDeleted => Some((
            warn("Not deleted", "Another program may have it open."),
            vec![],
        )),
        Told::Missing => plain(
            Icon::Info,
            "The file is gone",
            tr("It was moved or deleted.").to_owned(),
        ),
        Told::Back(true) => plain(
            Icon::Check,
            "Put back",
            tr("It is where it was.").to_owned(),
        ),
        Told::Back(false) => Some((
            warn("Not put back", "It may still be in the Recycle Bin."),
            vec![],
        )),
        Told::Copied(true) => plain(
            Icon::Copy,
            "Copied",
            tr("Paste it in a folder, a chat or an email.").to_owned(),
        ),
        Told::Reported => plain(
            Icon::Copy,
            "Copied",
            tr("Paste it in a chat or an email.").to_owned(),
        ),
        Told::Copied(false) => Some((warn("Not copied", "Another app has the clipboard."), vec![])),
        Told::Of(Shown::ReplayOff) => Some((
            warn("Nothing was saved", "Instant replay is off."),
            vec![Act::Replay],
        )),
        Told::Of(Shown::NothingYet) => {
            let line = if s.capture_when == capture_replay::ONLY_IN_APPS {
                "Instant replay waits for one of your apps."
            } else {
                "Instant replay waits for a game."
            };
            Some((warn("Nothing was saved", line), vec![]))
        }
        Told::Of(Shown::NoStart) => Some((
            warn("The recorder doesn't start", "Nothing can be recorded now."),
            vec![],
        )),
        Told::Of(Shown::Muted(voice, out)) => {
            let (icon, title, line) = match (voice, out) {
                (Voice::Pc, true) => (
                    Icon::VolumeX,
                    "The PC is muted in your videos",
                    "What you hear stays as it is.",
                ),
                (Voice::Pc, false) => (
                    Icon::Volume2,
                    "The PC is in your videos again",
                    "What you hear stays as it is.",
                ),
                (Voice::Mic, true) => (
                    Icon::MicOff,
                    "You are muted in your videos",
                    "What others hear stays as it is.",
                ),
                (Voice::Mic, false) => (
                    Icon::Mic,
                    "You are in your videos again",
                    "What others hear stays as it is.",
                ),
            };
            plain(icon, title, tr(line).to_owned())
        }
        Told::Of(Shown::NotRecording) => Some((
            warn("Nothing is being recorded", "Start a recording first."),
            vec![],
        )),
        Told::Of(Shown::Said(event)) => said(event, s, quiet, &warn),
    }?;
    let mut labels = acts.iter().map(Act::label);
    let first = labels.next();
    let message = first.into_iter().fold(message, Message::action);
    Some((labels.fold(message, Message::or), acts))
}

/// The recorder's own words that tell of no file.
fn said(
    event: &Event,
    s: &Settings,
    quiet: bool,
    warn: &dyn Fn(&str, &str) -> Message,
) -> Option<(Message, Vec<Act>)> {
    let some = |title, line| Some((warn(title, line), vec![]));
    match event {
        Event::RecordingStarted(_) if quiet => None,
        Event::RecordingStarted(_) => {
            let line = match s.shortcuts.get(Action::RecordVideo) {
                Some(key) => trf("{} ends it.", &[&key]),
                None => tr("It ends with the game, or when VANTA does.").to_owned(),
            };
            let message = Message::new(Icon::Video, tr("Recording started"), line);
            Some((message.tone(Tone::Info), vec![]))
        }
        Event::Held(true) => {
            let line = match s.shortcuts.get(Action::HoldRecording) {
                Some(key) => trf("Press {} to go on.", &[&key]),
                None => tr("Nothing is recorded until it goes on.").to_owned(),
            };
            let message = Message::new(Icon::Pause, tr("Recording paused"), line);
            Some((message.tone(Tone::Info), vec![]))
        }
        Event::Held(false) => {
            let line = tr("It is one video, without the pause.");
            let message = Message::new(Icon::Video, tr("Recording again"), line);
            Some((message.tone(Tone::Info), vec![]))
        }
        Event::Marked(_) => {
            let line = tr("A chapter of the recording begins here.");
            let message = Message::new(Icon::Pin, tr("Moment marked"), line);
            Some((message.tone(Tone::Info), vec![]))
        }
        Event::Full(_) => Some((
            warn("The drive is nearly full", "Nothing more is saved to it."),
            vec![Act::Folder],
        )),
        Event::Slow(_) => some(
            "The recording ended early",
            "The drive was too slow for it.",
        ),
        Event::Missing(voice, _) => match voice {
            Voice::Pc => some(
                "The PC's sound isn't recorded",
                "Windows doesn't give it to VANTA now.",
            ),
            Voice::Mic => some(
                "Your voice isn't recorded",
                "Windows finds no microphone now.",
            ),
        },
        Event::Wrong(_, faults, lines) => Some((
            warn("The video isn't right", wrong(faults)),
            vec![Act::Report(report(faults, lines))],
        )),
        Event::NotOver(e) if e.starts_with("webcam") => some(
            "You aren't in the video",
            "The camera is off or another app has it.",
        ),
        Event::NotOver(_) => some(
            "Clicks and keys aren't in the video",
            "Something went wrong. Try once more.",
        ),
        Event::Error(e) if e.starts_with("replay buffer") => some(
            "The replay is kept in memory now",
            "Its folder can't be used.",
        ),
        Event::Error(e) if e.starts_with("clipboard") => some(
            "The screenshot wasn't copied",
            "Another app has the clipboard.",
        ),
        Event::Error(e) => some(not_saved(e)?, "Something went wrong. Try once more."),
        _ => None,
    }
}

/// Whether a microphone, or a sound card, that is missing was told of: once
/// is enough, not with every game.
fn told_before(told: &Told) -> bool {
    static BEFORE: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];
    match told {
        Told::Of(Shown::Said(Event::Missing(voice, _))) => {
            BEFORE[*voice as usize].swap(true, Ordering::Relaxed)
        }
        _ => false,
    }
}

/// Shows what `told` says with `ui`, made only then; true when it did.
pub fn show(ui: &dyn Fn() -> Result<Rc<Ui>>, told: &Told, s: &Settings) -> Result<bool> {
    let Some((message, acts)) = message(told, s) else {
        return Ok(false);
    };
    toasts::show_choices(&ui()?, message, move |k| {
        if let Some(act) = acts.into_iter().nth(k) {
            act.run();
        }
    })?;
    Ok(true)
}

/// Ends the recorder, once what it writes is whole; what it had changed is
/// as it was.
pub fn stop() {
    capture_signs::let_go();
    recorder_host::stop();
    capture_quiet::let_go();
}

/// What came from the recorder, on the app's thread: true when something
/// of VANTA's shows for it.
pub fn arrived(ui: &dyn Fn() -> Result<Rc<Ui>>) -> Result<bool> {
    let mut showed = false;
    if CHANGED.swap(false, Ordering::Relaxed) {
        let records = capture_quiet::records();
        toasts::leave_out_of_captures(captures());
        alert_watch::set_recording(records);
        capture_quiet::follow(records, &saved());
        if let Some(app) = super::App::running() {
            app.set_recording_badge(records);
        }
        // One thing that cannot show takes none of the others with it.
        showed = capture_signs::follow(ui).unwrap_or_else(|e| {
            crate::log::error("capture", &e);
            false
        });
        capture_page::recorder_changed();
        capture_panel::recorder_changed();
    }
    if LISTED.swap(false, Ordering::Relaxed) {
        capture_gallery::listed_again();
        capture_panel::listed_again();
    }
    let news = std::mem::take(&mut *NEWS.lock_safe());
    if news.is_empty() {
        return Ok(showed);
    }
    let s = saved();
    for told in news.iter().filter(|t| !told_before(t)) {
        match show(ui, told, &s) {
            Ok(shown) => showed |= shown,
            Err(e) => crate::log::error("capture", &e),
        }
    }
    Ok(showed)
}

/// Something is captured now, so VANTA's toasts are left out of it.
pub fn captures() -> bool {
    let state = recorder_host::status().state;
    matches!(
        state,
        State::Keeping | State::Paused | State::Recording | State::Held
    )
}

/// What the tray's menu says of it.
pub fn doing() -> String {
    let words = match recorder_host::status().state {
        State::Recording => "Now recording",
        State::Held => "Recording paused",
        State::Keeping | State::Paused | State::Starting => "Instant replay is on",
        State::Waiting => "Instant replay is waiting for a game",
        State::Off | State::Failed => "Not recording",
    };
    tr(words).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Told> {
        let gone = Gone {
            files: vec![Binned {
                was: r"D:\Videos\VANTA\Ride\Ride 1.mp4".into(),
                now: r"D:\$Recycle.Bin\$R1.mp4".into(),
            }],
            ..Gone::default()
        };
        let some = Gone {
            left: 1,
            ..gone.clone()
        };
        let for_good = Gone {
            for_good: 1,
            ..Gone::default()
        };
        let mut all = vec![Told::Away, Told::NotDeleted, Told::Missing];
        all.extend([gone, some, for_good].map(|gone| Told::Deleted(Box::new(gone))));
        all.extend([true, false].map(Told::Back));
        all.extend([true, false].map(Told::Copied));
        all.push(Told::Reported);
        let file = Saved {
            path: r"D:\Videos\VANTA\Ride\Ride 1.mp4".into(),
            bytes: 104_857_600,
            picture: Some(Pixels {
                width: 1,
                height: 1,
                bgra: vec![255; 4],
            }),
        };
        for what in [What::Clip, What::Recording, What::Screenshot] {
            all.push(Told::Saved(what, file.clone()));
        }
        all.extend([true, false].map(|exact| Told::Trimmed(file.clone(), exact)));
        all.push(Told::NotTrimmed);
        all.push(Told::Mended(file));
        let said = [
            Event::RecordingStarted("a.mp4".into()),
            Event::Held(true),
            Event::Held(false),
            Event::Marked(3),
            Event::Full("a.mp4".into()),
            Event::Slow("a.mp4".into()),
            Event::Missing(Voice::Pc, "none".into()),
            Event::Missing(Voice::Mic, "none".into()),
            Event::NotOver("webcam: gone".into()),
            Event::NotOver("mouse and keys: gone".into()),
            Event::Wrong("a.mp4".into(), vec![Fault::Shut], vec![]),
            Event::Wrong("a.mp4".into(), vec![Fault::Long], vec![]),
            Event::Wrong("a.mp4".into(), vec![Fault::Times], vec![]),
            Event::Wrong("a.mp4".into(), vec![Fault::Black], vec![]),
            Event::Error("replay buffer: gone".into()),
            Event::Error("save: gone".into()),
            Event::Error("recording: gone".into()),
            Event::Error("screenshot: gone".into()),
            Event::Error("clipboard: gone".into()),
        ];
        all.extend(said.map(|e| Told::Of(Shown::Said(e))));
        all.extend([Shown::ReplayOff, Shown::NothingYet].map(Told::Of));
        all.extend([Shown::NoStart, Shown::NotRecording].map(Told::Of));
        for voice in Voice::ALL {
            all.extend([true, false].map(|on| Told::Of(Shown::Muted(voice, on))));
        }
        all
    }

    /// In both languages, and nothing of it is cut.
    #[test]
    fn every_notice_fits_its_line() {
        let mut cut = Vec::new();
        for language in ["en", "ar"] {
            crate::i18n::set_language(language);
            for when in ["games", "apps"] {
                let mut s = Settings::default();
                s.capture_when = when.into();
                for told in all() {
                    let (m, acts) = message(&told, &s).unwrap();
                    cut.extend(toasts::cut(&m));
                    let labels = usize::from(m.action.is_some()) + m.others.len();
                    assert_eq!(labels, acts.len(), "{told:?}");
                    if language == "ar" {
                        let arabic =
                            |t: &str| t.chars().any(|c| ('\u{620}'..='\u{64A}').contains(&c));
                        assert!(arabic(&m.title) && arabic(&m.line), "{m:?}");
                    }
                }
            }
        }
        crate::i18n::set_language("en");
        cut.sort();
        cut.dedup();
        assert!(cut.is_empty(), "{cut:#?}");
    }

    #[test]
    fn without_notices_only_what_went_wrong_is_said() {
        let mut s = Settings::default();
        s.capture_notices = false;
        let is_problem = |t: &Told| message(t, &s).is_some_and(|(m, _)| m.tone == Tone::Warn);
        let is_key = |t: &Told| {
            let held = Shown::Said(Event::Held(true));
            let on = Shown::Said(Event::Held(false));
            let marked = Shown::Said(Event::Marked(3));
            let asked = [held, on, marked].map(Told::Of);
            let done = matches!(
                t,
                Told::Of(Shown::Muted(..))
                    | Told::Deleted(_)
                    | Told::Back(_)
                    | Told::Copied(_)
                    | Told::Reported
                    | Told::Missing
                    | Told::Trimmed(..)
            );
            done || asked.contains(t)
        };
        for told in all() {
            let fine = matches!(
                told,
                Told::Saved(..)
                    | Told::Mended(_)
                    | Told::Of(Shown::Said(Event::RecordingStarted(_)))
            );
            assert_eq!(message(&told, &s).is_none(), fine, "{told:?}");
            assert!(fine || is_problem(&told) || is_key(&told), "{told:?}");
        }
        // The recorder's words for what the user cannot do anything about.
        let video = Event::Error("video: lost".into());
        assert!(message(&Told::Of(Shown::Said(video)), &Settings::default()).is_none());
    }

    #[test]
    fn a_video_that_is_not_right_has_a_report_without_its_name() {
        let path = PathBuf::from(r"D:\Videos\VANTA\Someone\Ride 1.mp4");
        let lines = vec!["Length: 590.00 s".to_owned(), "Key frames: 3".to_owned()];
        let event = Event::Wrong(path, vec![Fault::Long, Fault::Black], lines);
        let told = Told::Of(Shown::Said(event));
        let (m, acts) = message(&told, &Settings::default()).unwrap();
        assert_eq!(m.line, "It is longer than you chose.");
        let [Act::Report(text)] = &acts[..] else {
            panic!("{acts:?}");
        };
        assert!(text.starts_with("VANTA "), "{text}");
        assert!(text.contains("long, black") && text.contains("Key frames: 3"));
        assert!(!text.contains("Someone") && !text.contains("Ride"));
    }

    #[test]
    fn a_wish_is_what_the_settings_say() {
        use capture_replay::Room;
        capture_replay::use_fake(Some(Room {
            memory: 16 << 30,
            drives: vec!['C', 'D'],
        }));
        let mut s = Settings::default();
        s.capture_folder = r"D:\Clips".into();
        s.capture_buffer_folder = r"D:\Buffer".into();
        s.capture_keep = "drive".into();
        s.capture_when = "apps".into();
        s.capture_apps = vec![r"C:\Paint\Paint.exe".into()];
        s.capture_seconds = 600;
        s.capture_mic_volume = 1.5;
        // One recording needs none of the replay's.
        let w = wish(&s, &[]);
        assert!(!w.replay);
        let o = &w.options;
        assert_eq!((o.seconds, o.keep, &o.buffer), (15, Keep::Memory, &None));
        assert_eq!(o.folder, Path::new(r"D:\Clips"));
        assert_eq!(o.gains, [1.0, 1.5]);
        s.capture_replay = true;
        let w = wish(&s, &[]);
        assert_eq!(
            (w.when, &w.apps[..]),
            (When::Apps, &["paint.exe".into()][..])
        );
        let o = &w.options;
        let buffer = Some(PathBuf::from(r"D:\Buffer\VANTA replay"));
        assert_eq!((o.seconds, o.keep, &o.buffer), (600, Keep::Drive, &buffer));
        capture_replay::use_fake(None);
    }

    #[test]
    fn each_key_has_a_number_of_its_own() {
        let mut ids: Vec<i32> = KEYS.iter().map(|k| k.1).collect();
        ids.extend([1, 2, 3, 4, 5]);
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), KEYS.len() + 5);
        let none = || Err(windows::core::Error::empty());
        assert!(!shortcut(4, &none).unwrap());
        assert!(shortcut(10, &none).unwrap(), "it needs no window");
        assert!(shortcut(18, &none).is_err());
    }

    /// A part that was drawn is told to the recorder as it is.
    #[test]
    fn the_part_drawn_is_the_part_captured() {
        let part = ScreenPart {
            screen: "DISPLAY2".into(),
            x: -5,
            y: 40,
            w: 300,
            h: 200,
        };
        let source = source_of(&part);
        assert_eq!(Source::parse(&source.word()), Some(source.clone()));
        assert!(matches!(source, Source::Part { area, .. } if (area.w, area.h) == (300, 200)));
    }
}
