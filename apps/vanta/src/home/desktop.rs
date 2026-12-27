//! The Desktop page (`07` P3.1): what the desktop shows. Ordered as
//! Windows' own Background page (`_dev/decisions.md`): the background (a
//! picture or a slideshow), Windows' recent pictures and Browse, the fit;
//! on more than one screen, the same picture on each, one each, or one
//! across them all. Then the adjustments (dim, blur, tint) and the way
//! back to Windows' own background. A live preview of the screens stays
//! above the options (`02` §8).
//!
//! A picture and a slideshow are Windows' own wallpaper, given through
//! the ledger (`vanta_core::ledger::Target::Desktop`, source
//! [`WALLPAPER`]): what Windows showed before is what "Put back" gives
//! back. An adjusted picture is a copy VANTA makes
//! ([`crate::desktop_copy`]); the original is never touched. Each choice
//! applies as it is made (a slider's when it settles), on a thread, one
//! at a time.
//!
//! The preview marks each screen with Direct2D calls (`marks`), hence
//! `unsafe`.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Mutex;

use image::RgbImage;
use vanta_core::desktop::{
    self, Adjust, Facts, Pause, Source, INTERVALS, MOST_BLUR, MOST_DIM, MOST_FPS, MOST_TINT,
    PAUSE_AT, PAUSE_LEAST, PAUSE_MOST,
};
use vanta_core::desktop_background::{DesktopBackground, Fit, Screen, View};
use vanta_core::ledger::migrate::WALLPAPER;
use vanta_core::ledger::{self, Change, Edit, Ledger, System, Target, Value};
use vanta_core::settings::Settings;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::surface::d2d;
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, Color, BG_RAISED, LINE_SUBTLE, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Tile, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::picture::{draw_pixels, Picture, Pixels};
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::status::{Banner, Tone};
use vanta_ui::widgets::{centred, Context, Range, Widget};
use vanta_ui::Ui;
use windows::core::Result as WinResult;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ROUNDED_RECT};

use super::aesthetics_look::COLOURS;
use super::options::Index;
use super::page::Frame;
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::file_dialog::{self, Owner};
use crate::i18n::{arabic, tr, trf};
use crate::lock_ext::LockSafe;

const PAGE: &str = "Desktop";

/// The page's groups apart.
const GROUP_GAP: f32 = space::SCALE[6];

/// What the background can be, in the order the select lists it.
const SOURCES: [(Source, &str); 4] = [
    (Source::Picture, "Picture"),
    (Source::Slideshow, "Slideshow"),
    (Source::Video, "Video"),
    (Source::WallpaperEngine, "Wallpaper Engine"),
];

/// The fits a picture offers (Span is "Across all screens").
const FITS: [(Fit, &str); 6] = [
    (Fit::Fill, "Fill"),
    (Fit::Fit, "Fit"),
    (Fit::Stretch, "Stretch"),
    (Fit::Tile, "Tiled"),
    (Fit::Center, "Centre"),
    (Fit::Custom, "Custom"),
];

/// How a picture goes on more than one screen.
const SCREENS: [&str; 3] = [
    "Same on every screen",
    "Each screen its own",
    "Across all screens",
];
const SAME: usize = 0;
const EACH: usize = 1;
const ACROSS: usize = 2;

/// The slideshow's intervals as Windows names them ([`INTERVALS`]).
const EVERY: [&str; 6] = [
    "1 minute",
    "10 minutes",
    "30 minutes",
    "1 hour",
    "6 hours",
    "1 day",
];

/// A preview's picture: decoded at most this many pixels along its longer
/// side.
const THUMB: u32 = 640;

/// A recent picture's tile: 16:9, this wide (DIPs).
const RECENT_WIDTH: f32 = 88.0;

/// The most of Windows' recent pictures shown (Windows keeps five).
const RECENT_MOST: usize = 5;

/// The pictures offered to Browse (what Windows and VANTA both read).
const PICTURES: [&str; 4] = crate::there::PICTURES;

/// The videos the player takes (`desktop_background::is_video`).
const VIDEOS: [&str; 7] = ["mp4", "mov", "wmv", "mkv", "webm", "avi", "m4v"];

/// The ledger's source for Windows' picture quality (0.1.0's Full quality).
pub const QUALITY: &str = "wallpaper-quality";

/// A decoded picture: its pixels at most [`THUMB`] long, and its own size.
#[derive(Clone)]
pub(super) struct Thumb {
    pub(super) rgb: Rc<RgbImage>,
    size: (u32, u32),
}

/// What tests give the page in place of Windows.
#[derive(Clone, Debug, Default)]
pub struct Given {
    /// The screens attached.
    pub screens: Vec<Screen>,
    /// Windows' recent pictures.
    pub recent: Vec<String>,
    /// What Windows shows.
    pub shows: Option<Value>,
    /// What each video file is.
    pub videos: Vec<(String, Facts)>,
    /// The power-saving graphics card, when the PC has one apart from its
    /// high-performance card.
    pub card: Option<String>,
    /// Whether Windows has a screen in HDR mode.
    pub hdr_screens: bool,
}

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    rebuild: Option<Rc<dyn Fn()>>,
    given: Option<Given>,
    /// What the page gave Windows, newest last (tests: in place of it).
    gave: Vec<Value>,
    /// The screens, read when the window opens.
    screens: Option<Vec<Screen>>,
    /// What Windows shows, read when the window opens.
    shows: Option<Value>,
    recent: Vec<String>,
    thumbs: HashMap<String, Option<Thumb>>,
    /// The power-saving card, read once.
    card: Option<Option<String>>,
    /// Whether a screen is in HDR mode, read once.
    hdr_screens: Option<bool>,
    decoding: HashSet<String>,
    busy: bool,
    queued: bool,
    /// Put back was asked for while a change was being made.
    back: bool,
    failed: Option<String>,
    /// "Each screen its own" chosen while every screen still shows the
    /// same picture.
    each: bool,
    /// The screen a picture goes to, with each its own.
    screen: usize,
    /// The page was built while a change was being made (its Put back
    /// waits for it): built again once it is made.
    built_busy: bool,
    /// VANTA's background is on Windows (the ledger has it).
    applied: bool,
}

/// The page's live controls while it shows.
struct Shown {
    stage: PreviewStage,
    /// The window's scale (pixels a DIP).
    scale: f32,
    recent: Vec<(String, Picture)>,
    /// Each screen's preview as drawn now.
    drawn: RefCell<Vec<([f32; 4], Rc<Pixels>)>>,
    /// Which screens play the video (each gets the play mark).
    playing: RefCell<Vec<bool>>,
    /// The pictures it is drawn from.
    paths: RefCell<Vec<String>>,
    /// The screen a chosen picture goes on, with each its own.
    target: Option<usize>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static SHOWN: RefCell<Weak<Shown>> = RefCell::default();
}

/// The window opens: Windows is read again.
pub fn fresh() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.screens = None;
        s.shows = None;
        s.failed = None;
        s.each = false;
        s.screen = 0;
        // A picture may be another under the same name by now.
        s.thumbs.clear();
    });
    super::desktop_engine::fresh();
}

/// The settings window went: the small pictures are let go.
pub fn let_go() {
    STATE.with(|s| s.borrow_mut().thumbs.clear());
}

/// Windows changed something: with other screens than the page shows, it is
/// made again for them.
pub fn screens_changed() {
    if SHOWN.with(|s| s.borrow().upgrade()).is_none() {
        return;
    }
    let shown = STATE.with(|s| {
        let s = s.borrow();
        s.screens.clone().filter(|_| s.given.is_none())
    });
    let Some(shown) = shown else {
        return;
    };
    if shown != vanta_core::desktop_background::screens() {
        STATE.with(|s| s.borrow_mut().screens = None);
        rebuild_later();
    }
}

/// The page's way to the UI thread from another.
pub(super) fn poster() -> Option<vanta_ui::Poster> {
    STATE
        .with(|s| s.borrow().ui.upgrade())
        .and_then(|ui| ui.poster().ok())
}

/// From now on the page reads `given` in place of Windows and gives it
/// nothing (none: Windows again): tests and the gate's pictures.
pub fn use_windows(given: Option<Given>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.given = given;
        s.gave.clear();
        s.card = None;
        s.hdr_screens = None;
        s.screens = None;
        s.shows = None;
        s.failed = None;
        s.applied = false;
        s.each = false;
        s.screen = 0;
    });
}

/// What the page gave Windows so far (tests).
pub fn gave() -> Vec<Value> {
    STATE.with(|s| s.borrow().gave.clone())
}

/// The preview as drawn now (tests): each screen's place on the stage
/// (DIPs) and its pixels.
pub fn preview() -> Vec<([f32; 4], Pixels)> {
    SHOWN
        .with(|s| s.borrow().upgrade())
        .map(|s| {
            s.drawn
                .borrow()
                .iter()
                .map(|(p, px)| (*p, (**px).clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a change is being made.
pub fn busy() -> bool {
    STATE.with(|s| s.borrow().busy)
}

/// The settings window gives what builds it again.
pub fn on_rebuild(f: impl Fn() + 'static) {
    STATE.with(|s| s.borrow_mut().rebuild = Some(Rc::new(f)));
}

fn rebuild() {
    let hook = STATE.with(|s| s.borrow().rebuild.clone());
    if let Some(f) = hook {
        f();
    }
}

/// The window built again once the input it is handling is done.
pub(super) fn rebuild_later() {
    let ui = STATE.with(|s| s.borrow().ui.upgrade());
    if let Some(poster) = ui.and_then(|ui| ui.poster().ok()) {
        poster.post(rebuild);
    }
}

fn data() -> Option<PathBuf> {
    vanta_core::paths::data_dir()
}

fn settings() -> Settings {
    data().map_or_else(Settings::default, |d| {
        vanta_core::settings::load_settings(&d)
    })
}

/// Changes the settings with `change`, saves them, and gives Windows what
/// they now ask for.
pub(super) fn save(change: impl FnOnce(&mut Settings)) {
    let Some(dir) = data() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        crate::log::error("desktop", &e);
    }
    apply();
}

// ------------------------------------------------------------ Windows

/// Windows' recent pictures (`BackgroundHistoryPath0..4`), those still
/// there.
fn recent_in_windows() -> Vec<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    let Ok(key) = winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers")
    else {
        return Vec::new();
    };
    (0..RECENT_MOST)
        .filter_map(|i| {
            key.get_value::<String, _>(format!("BackgroundHistoryPath{i}"))
                .ok()
        })
        .filter(|p| is_there(p))
        .collect()
}

/// Reads the screens, what Windows shows and its recent pictures, once a
/// window.
fn read_windows() {
    let given = STATE.with(|s| s.borrow().given.clone());
    let (screens, shows, recent, applied) = match given {
        Some(g) => (g.screens, g.shows, g.recent, None),
        None => {
            let shows = vanta_core::ledger::windows::Windows
                .read(&Target::Desktop)
                .ok();
            let applied = data().map(|d| Ledger::sources_in(&d).iter().any(|s| s == WALLPAPER));
            (
                vanta_core::desktop_background::screens(),
                shows,
                recent_in_windows(),
                applied,
            )
        }
    };
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.screens = Some(screens);
        s.shows = shows;
        s.recent = recent;
        if let Some(a) = applied {
            s.applied = a;
        }
    });
}

/// What Windows is to show for the settings `s` on `screens`; `None` when
/// it shows none of VANTA's (a video plays in front of what it has).
fn wanted(dir: &Path, s: &Settings, screens: &[Screen]) -> Result<Option<Value>, String> {
    let ids: Vec<String> = screens.iter().map(|x| x.id.clone()).collect();
    match desktop::source(s) {
        Some(Source::Picture) => {
            // Nothing chosen yet: Windows keeps what it shows.
            let Some(bg) = s
                .desktop_background
                .as_ref()
                .filter(|b| b.paths().next().is_some())
            else {
                return Ok(None);
            };
            let adjust = Adjust::of(s);
            let mut failed = None;
            let value = desktop::pictures(bg, &ids, |id, path| {
                let Some(screen) = screens.iter().find(|x| x.id == id) else {
                    return path.to_owned();
                };
                crate::desktop_copy::file_for(dir, bg, path, screen, adjust).unwrap_or_else(|e| {
                    failed = Some(e);
                    path.to_owned()
                })
            });
            match failed {
                Some(e) => Err(e),
                None => Ok(Some(value)),
            }
        }
        Some(Source::Slideshow) if !s.desktop.album.is_empty() => {
            let fit = s.desktop_background.as_ref().map_or(Fit::Fill, |b| b.fit);
            Ok(Some(desktop::slideshow(&s.desktop, fit)))
        }
        _ => Ok(None),
    }
}

/// The files `value` shows (the copies to keep).
fn files_of(value: &Value) -> Vec<String> {
    match value {
        Value::Desktop { pictures, .. } => pictures.iter().map(|(_, p)| p.clone()).collect(),
        _ => Vec::new(),
    }
}

/// Windows' picture quality as the settings ask (0.1.0's Full quality:
/// Windows otherwise saves a photo again at 85 %).
fn quality_edit(on: bool) -> Edit {
    if on {
        Edit::Apply {
            source: QUALITY.to_owned(),
            changes: vec![Change {
                target: Target::Registry {
                    hive: ledger::Hive::User,
                    key: r"Control Panel\Desktop".into(),
                    name: "JPEGImportQuality".into(),
                },
                value: Value::dword(100),
            }],
        }
    } else {
        Edit::Undo {
            source: QUALITY.to_owned(),
        }
    }
}

/// Gives Windows what the settings ask for, on a thread, one change at a
/// time.
fn apply() {
    let busy = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.busy {
            s.queued = true;
            // Chosen after Put back: that is what is wanted now.
            s.back = false;
        }
        std::mem::replace(&mut s.busy, true)
    });
    if busy {
        return;
    }
    let (ui, given, screens) = STATE.with(|s| {
        let s = s.borrow();
        (
            s.ui.upgrade(),
            s.given.is_some(),
            s.screens.clone().unwrap_or_default(),
        )
    });
    let (Some(poster), Some(dir)) = (ui.and_then(|u| u.poster().ok()), data()) else {
        STATE.with(|s| s.borrow_mut().busy = false);
        return;
    };
    let s = vanta_core::settings::load_settings(&dir);
    let started = std::thread::Builder::new()
        .name("vanta-desktop".into())
        .spawn(move || {
            let done = give(&dir, &s, &screens, given);
            poster.post(move || applied(done));
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().busy = false);
        crate::log::error("desktop", &e);
    }
}

/// What a change gave: the value given (tests keep it), whether VANTA's
/// background is on Windows now, and what went wrong.
struct Done {
    value: Option<Value>,
    applied: Option<bool>,
    failed: Option<String>,
}

/// Gives Windows `s`'s background (with `given`, only works it out).
fn give(dir: &Path, s: &Settings, screens: &[Screen], given: bool) -> Done {
    let value = match wanted(dir, s, screens) {
        Ok(v) => v,
        Err(e) => {
            return Done {
                value: None,
                applied: None,
                failed: Some(e),
            }
        }
    };
    if given {
        return Done {
            value,
            applied: Some(true),
            failed: None,
        };
    }
    let Some(v) = value.clone() else {
        return Done {
            value,
            applied: None,
            failed: None,
        };
    };
    let _held = ledger::lock();
    let mut sys = vanta_core::ledger::windows::Windows;
    let mut book = match Ledger::open(dir, &sys) {
        Ok(b) => b,
        Err(e) => {
            return Done {
                value: None,
                applied: None,
                failed: Some(e),
            }
        }
    };
    let quality = s.wallpaper_full_quality && matches!(desktop::source(s), Some(Source::Picture));
    let mut edits = vec![Edit::Apply {
        source: WALLPAPER.to_owned(),
        changes: vec![Change {
            target: Target::Desktop,
            value: v.clone(),
        }],
    }];
    if quality || book.has(QUALITY) {
        edits.insert(0, quality_edit(quality));
    }
    let failures = book.edit(&mut sys, &edits);
    let failed = failures.first().map(|f| f.why.clone());
    crate::desktop_copy::sweep(dir, &files_of(&v));
    Done {
        value,
        applied: Some(book.has(WALLPAPER)),
        failed,
    }
}

/// A change was made (or not): the next one goes, and the page says what
/// went wrong.
fn applied(done: Done) {
    super::changed::elsewhere();
    if let Some(e) = &done.failed {
        crate::log::error("desktop", e);
    }
    let (queued, changed) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = false;
        if let Some(v) = done.value.clone() {
            if s.given.is_some() {
                s.gave.push(v.clone());
                s.shows = Some(v);
            }
        }
        let was = (s.applied, s.failed.clone());
        if let Some(a) = done.applied {
            s.applied = a;
        }
        s.failed = done.failed.clone();
        (
            std::mem::take(&mut s.queued),
            was != (s.applied, s.failed.clone()) || std::mem::take(&mut s.built_busy),
        )
    });
    if STATE.with(|s| std::mem::take(&mut s.borrow_mut().back)) {
        // The change that is on now is taken back with the rest.
        take_back();
        return;
    }
    if queued {
        apply();
    }
    if changed {
        rebuild();
    }
}

/// Puts back what Windows showed before VANTA's background, and forgets
/// VANTA's.
pub fn put_back() {
    let Some(dir) = data() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    s.desktop_background = None;
    s.desktop.source = None;
    s.desktop.video = None;
    s.video_wallpaper_enabled = false;
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        crate::log::error("desktop", &e);
    }
    let waits = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.back = s.busy;
        s.queued &= !s.busy;
        s.busy
    });
    // The change being made still puts VANTA's on: taken back after it.
    if !waits {
        take_back();
    }
}

/// Windows' own background back on, once no change is being made.
fn take_back() {
    let Some(dir) = data() else {
        return;
    };
    let given = STATE.with(|s| s.borrow().given.is_some());
    if given {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.applied = false;
            s.shows = s.given.as_ref().and_then(|g| g.shows.clone());
        });
        rebuild_later();
        return;
    }
    let ui = STATE.with(|s| s.borrow().ui.upgrade());
    let Some(poster) = ui.and_then(|u| u.poster().ok()) else {
        return;
    };
    STATE.with(|s| s.borrow_mut().busy = true);
    let started = std::thread::Builder::new()
        .name("vanta-desktop".into())
        .spawn(move || {
            let _held = ledger::lock();
            let mut sys = vanta_core::ledger::windows::Windows;
            let failed = match Ledger::open(&dir, &sys) {
                Ok(mut book) => {
                    let edits = [
                        Edit::Undo {
                            source: WALLPAPER.to_owned(),
                        },
                        quality_edit(false),
                    ];
                    let failures = book.edit(&mut sys, &edits);
                    // Not put back: Windows still shows the copies.
                    if failures.is_empty() {
                        crate::desktop_copy::sweep(&dir, &[]);
                    }
                    failures.first().map(|f| f.why.clone())
                }
                Err(e) => Some(e),
            };
            let shows = sys.read(&Target::Desktop).ok();
            poster.post(move || {
                super::changed::elsewhere();
                let queued = STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.busy = false;
                    s.applied = failed.is_some();
                    s.failed = failed;
                    s.shows = shows;
                    std::mem::take(&mut s.queued)
                });
                if queued {
                    apply();
                }
                rebuild();
            });
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().busy = false);
        crate::log::error("desktop", &e);
    }
}

// ------------------------------------------------------------ pictures

/// Decodes `path` for the preview on a thread, once; the page shows it
/// when it is ready.
pub(super) fn want_thumb(path: &str) {
    if path.is_empty() {
        return;
    }
    let (have, poster) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let have = s.thumbs.contains_key(path) || !s.decoding.insert(path.to_owned());
        (have, s.ui.upgrade().and_then(|u| u.poster().ok()))
    });
    let Some(poster) = poster.filter(|_| !have) else {
        return;
    };
    let path = path.to_owned();
    read_soon(
        crate::there::is_far(&path),
        Box::new(move || {
            // A video's facts too, unless kept: the Quality rows then
            // follow.
            let video = vanta_core::desktop_background::is_video(&path);
            let new_facts = video && crate::video_facts::kept(&path).is_none() && {
                crate::video_facts::read_kept(&path);
                true
            };
            let read = if video {
                video_thumb(&path)
            } else {
                crate::desktop_copy::opened(Path::new(&path))
                    .ok()
                    .map(|img| {
                        let size = (img.width(), img.height());
                        (img.thumbnail(THUMB, THUMB).to_rgb8(), size)
                    })
            };
            poster.post(move || thumb_read(path, read, new_facts));
        }),
    );
}

/// Pictures waiting to be read: a library may ask for hundreds at once.
#[derive(Default)]
struct Waiting {
    jobs: VecDeque<Job>,
    /// The threads reading now.
    threads: usize,
}

type Job = Box<dyn FnOnce() + Send>;

/// Those on this PC, and those on another, which may not answer: they keep
/// only one another waiting.
static WAITING: [Mutex<Waiting>; 2] = [
    Mutex::new(Waiting {
        jobs: VecDeque::new(),
        threads: 0,
    }),
    Mutex::new(Waiting {
        jobs: VecDeque::new(),
        threads: 0,
    }),
];

/// How many threads read each kind, at most.
const READERS: [usize; 2] = [2, 1];

/// Has `job` done on one of the threads for it, in its turn.
fn read_soon(far: bool, job: Job) {
    let kind = usize::from(far);
    let start = {
        let mut waiting = WAITING[kind].lock_safe();
        waiting.jobs.push_back(job);
        let start = waiting.threads < READERS[kind];
        waiting.threads += usize::from(start);
        start
    };
    if !start {
        return;
    }
    let started = std::thread::Builder::new()
        .name("vanta-desktop-picture".into())
        .spawn(move || loop {
            let job = {
                let mut waiting = WAITING[kind].lock_safe();
                let job = waiting.jobs.pop_front();
                if job.is_none() {
                    waiting.threads -= 1;
                }
                job
            };
            match job {
                Some(job) => job(),
                None => return,
            }
        });
    if let Err(e) = started {
        WAITING[kind].lock_safe().threads -= 1;
        crate::log::error("desktop", &e);
    }
}

fn thumb_read(path: String, read: Option<(RgbImage, (u32, u32))>, new_facts: bool) {
    let thumb = read.map(|(rgb, size)| Thumb {
        rgb: Rc::new(rgb),
        size,
    });
    let given = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.decoding.remove(&path);
        s.thumbs.insert(path.clone(), thumb.clone());
        s.given.is_some()
    });
    // The Quality rows follow what the video is.
    if new_facts && !given {
        rebuild_later();
    }
    if let Some(t) = &thumb {
        super::desktop_engine::thumb_ready(&path, &t.rgb);
    }
    let Some(shown) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    if let Some(t) = thumb {
        for (p, picture) in &shown.recent {
            if *p == path {
                let pixels = pixels(&cover(&t.rgb, (16, 9), 160));
                if let Err(e) = picture.set_pixels(Some(Rc::new(pixels))) {
                    crate::log::error("desktop", &e);
                }
            }
        }
    }
    // The rest of a library is not in the preview.
    let previewed = shown.paths.borrow().contains(&path);
    if previewed {
        redraw(&shown, &settings());
    }
}

/// Windows' own thumbnail of a video, as File Explorer shows it, and the
/// video's size.
fn video_thumb(path: &str) -> Option<(RgbImage, (u32, u32))> {
    let (rgba, w, h) = crate::thumbnail::of(Path::new(path), THUMB as i32)?;
    let rgb = image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, rgba)?).to_rgb8();
    Some((rgb, video_size(path).unwrap_or((w, h))))
}

/// A video's frame size, as Windows' properties of it say
/// (`System.Video.FrameWidth`, `FrameHeight`).
fn video_size(path: &str) -> Option<(u32, u32)> {
    use windows::core::{GUID, HSTRING};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};
    const VIDEO: GUID = GUID::from_u128(0x6444_0491_4c8b_11d1_8b70_0800_36b1_1a03);
    // SAFETY: a shell item of the file (COM is started by the thumbnail
    // read before) and two plain reads of its properties.
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let w = item
            .GetUInt32(&PROPERTYKEY {
                fmtid: VIDEO,
                pid: 3,
            })
            .ok()?;
        let h = item
            .GetUInt32(&PROPERTYKEY {
                fmtid: VIDEO,
                pid: 4,
            })
            .ok()?;
        (w > 0 && h > 0).then_some((w, h))
    }
}

pub(super) fn thumb(path: &str) -> Option<Thumb> {
    STATE.with(|s| s.borrow().thumbs.get(path).cloned().flatten())
}

/// What a video is, once read (tests: as given).
fn facts_of(path: &str) -> Option<Facts> {
    STATE.with(|s| match &s.borrow().given {
        Some(g) => g.videos.iter().find(|(p, _)| p == path).map(|(_, f)| *f),
        None => crate::video_facts::kept(path).flatten(),
    })
}

/// The power-saving card's name, when the PC has one apart from its
/// high-performance card (tests: as given).
fn card() -> Option<String> {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(g) = &s.given {
            return g.card.as_deref().map(desktop::card_name);
        }
        s.card
            .get_or_insert_with(|| {
                crate::video_facts::power_saving_name().map(|n| desktop::card_name(&n))
            })
            .clone()
    })
}

/// Whether Windows has a screen in HDR mode (tests: as given).
fn hdr_screens() -> bool {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(g) = &s.given {
            return g.hdr_screens;
        }
        *s.hdr_screens
            .get_or_insert_with(|| !crate::video_facts::screens_in_hdr().is_empty())
    })
}

/// `rgb` cut to fill a `shape` (width to height), `width` pixels wide.
pub(super) fn cover(rgb: &RgbImage, shape: (u32, u32), width: u32) -> RgbImage {
    let height = (width * shape.1 / shape.0).max(1);
    let k =
        (width as f32 / rgb.width().max(1) as f32).max(height as f32 / rgb.height().max(1) as f32);
    let (w, h) = (
        ((rgb.width() as f32 * k).round() as u32).max(width),
        ((rgb.height() as f32 * k).round() as u32).max(height),
    );
    let big = image::imageops::resize(rgb, w, h, image::imageops::FilterType::Triangle);
    image::imageops::crop_imm(&big, (w - width) / 2, (h - height) / 2, width, height).to_image()
}

/// Pixels for drawing: blue, green, red, opaque.
pub(super) fn pixels(rgb: &RgbImage) -> Pixels {
    let mut bgra = Vec::with_capacity((rgb.width() * rgb.height() * 4) as usize);
    for p in rgb.pixels() {
        bgra.extend_from_slice(&[p.0[2], p.0[1], p.0[0], 255]);
    }
    Pixels {
        width: rgb.width(),
        height: rgb.height(),
        bgra,
    }
}

/// What a screen at `rect` on the desktop (pixels) shows of a picture of
/// `size` pixels (decoded as `rgb`) fitted as `fit` (Span over the
/// desktop's `all`; Custom framed as `view`), drawn `out` pixels large.
pub fn compose(
    rgb: &RgbImage,
    size: (u32, u32),
    fit: Fit,
    view: View,
    rect: [i32; 4],
    all: [i32; 4],
    out: (u32, u32),
) -> RgbImage {
    let (sw, sh) = (
        (rect[2] - rect[0]).max(1) as f32,
        (rect[3] - rect[1]).max(1) as f32,
    );
    let (pw, ph) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let (x0, y0) = (rect[0] as f32, rect[1] as f32);
    // Where the whole picture lies on the desktop (left, top, width,
    // height); Tile repeats it from the screen's corner.
    let placed = |w: f32, h: f32, cx: f32, cy: f32| (cx - w / 2.0, cy - h / 2.0, w, h);
    let (mid_x, mid_y) = (x0 + sw / 2.0, y0 + sh / 2.0);
    let place = match fit {
        Fit::Fill => {
            let k = (sw / pw).max(sh / ph);
            placed(pw * k, ph * k, mid_x, mid_y)
        }
        Fit::Fit => {
            let k = (sw / pw).min(sh / ph);
            placed(pw * k, ph * k, mid_x, mid_y)
        }
        Fit::Stretch => (x0, y0, sw, sh),
        Fit::Center | Fit::Tile => {
            if fit == Fit::Tile {
                (x0, y0, pw, ph)
            } else {
                placed(pw, ph, mid_x, mid_y)
            }
        }
        Fit::Span => {
            let (aw, ah) = (
                (all[2] - all[0]).max(1) as f32,
                (all[3] - all[1]).max(1) as f32,
            );
            let k = (aw / pw).max(ah / ph);
            placed(
                pw * k,
                ph * k,
                all[0] as f32 + aw / 2.0,
                all[1] as f32 + ah / 2.0,
            )
        }
        Fit::Custom => {
            let c = view.crop((pw, ph), (sw, sh));
            let (w, h) = (sw / (c[2] - c[0]).max(1e-4), sh / (c[3] - c[1]).max(1e-4));
            (x0 - c[0] * w, y0 - c[1] * h, w, h)
        }
    };
    let tile = fit == Fit::Tile;
    let (rw, rh) = (rgb.width().max(1), rgb.height().max(1));
    RgbImage::from_fn(out.0.max(1), out.1.max(1), |u, v| {
        let dx = x0 + (u as f32 + 0.5) * sw / out.0.max(1) as f32;
        let dy = y0 + (v as f32 + 0.5) * sh / out.1.max(1) as f32;
        let (mut fx, mut fy) = ((dx - place.0) / place.2, (dy - place.1) / place.3);
        if tile {
            fx = fx.rem_euclid(1.0);
            fy = fy.rem_euclid(1.0);
        }
        if !(0.0..1.0).contains(&fx) || !(0.0..1.0).contains(&fy) {
            return image::Rgb([0, 0, 0]);
        }
        let px = ((fx * rw as f32) as u32).min(rw - 1);
        let py = ((fy * rh as f32) as u32).min(rh - 1);
        *rgb.get_pixel(px, py)
    })
}

/// The screens laid in a stage of `size` (DIPs): each one's place there
/// (left, top, width, height), the desktop's shape kept, centred.
pub fn layout(screens: &[Screen], size: (f32, f32)) -> Vec<[f32; 4]> {
    let Some(all) = union(screens) else {
        return Vec::new();
    };
    let pad = space::SCALE[6];
    let (aw, ah) = (
        (all[2] - all[0]).max(1) as f32,
        (all[3] - all[1]).max(1) as f32,
    );
    let k = ((size.0 - 2.0 * pad) / aw)
        .min((size.1 - 2.0 * pad) / ah)
        .max(0.0);
    let (ox, oy) = ((size.0 - aw * k) / 2.0, (size.1 - ah * k) / 2.0);
    // A hairline between screens that touch.
    let gap = if screens.len() > 1 {
        space::SCALE[1] / 2.0
    } else {
        0.0
    };
    screens
        .iter()
        .map(|s| {
            [
                ox + (s.rect[0] - all[0]) as f32 * k + gap,
                oy + (s.rect[1] - all[1]) as f32 * k + gap,
                ((s.rect[2] - s.rect[0]) as f32 * k - 2.0 * gap).max(1.0),
                ((s.rect[3] - s.rect[1]) as f32 * k - 2.0 * gap).max(1.0),
            ]
        })
        .collect()
}

fn union(screens: &[Screen]) -> Option<[i32; 4]> {
    screens.iter().map(|s| s.rect).reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })
}

/// What each screen of the preview shows for the settings `s`: its
/// picture's path and how it fits, or what Windows shows.
fn preview_of(
    s: &Settings,
    screens: &[Screen],
    shows: Option<&Value>,
) -> Vec<(String, Fit, View, bool)> {
    let ours = desktop::source(s);
    let bg = s.desktop_background.as_ref();
    let video = desktop::video(s).filter(|_| ours == Some(Source::Video));
    // A video that is gone, or that Windows could not play, plays nowhere:
    // Windows' picture shows there.
    let unplayable = crate::video_supervisor::failed();
    let plays =
        |path: &str| !path.is_empty() && is_there(path) && !unplayable.iter().any(|f| f == path);
    screens
        .iter()
        .map(|x| match (ours, bg) {
            (Some(Source::Video), _)
                if video.as_ref().is_some_and(|v| plays(v.path_for(&x.id))) =>
            {
                let v = video.as_ref().map_or_else(nothing, Clone::clone);
                (v.path_for(&x.id).to_owned(), v.fit, View::default(), true)
            }
            // Until one is chosen, Windows' own (below).
            (Some(Source::Picture), Some(b)) if desktop::picture_chosen(s) => {
                (b.path_for(&x.id).to_owned(), b.fit, b.view_for(&x.id), true)
            }
            // A Wallpaper Engine wallpaper: its preview picture, not
            // adjusted (Wallpaper Engine draws it).
            (Some(Source::WallpaperEngine), _) if engine_preview(s, &x.id).is_some() => (
                engine_preview(s, &x.id).unwrap_or_default(),
                Fit::Fill,
                View::default(),
                false,
            ),
            (Some(Source::Slideshow), _) if first_picture(&s.desktop.album).is_some() => (
                first_picture(&s.desktop.album).unwrap_or_default(),
                bg.map_or(Fit::Fill, |b| b.fit),
                View::default(),
                false,
            ),
            _ => match shows {
                Some(Value::Desktop { pictures, fit, .. }) => (
                    pictures
                        .iter()
                        .find(|(id, _)| *id == x.id)
                        .map(|(_, p)| p.clone())
                        .unwrap_or_default(),
                    Fit::from_position(*fit),
                    View::default(),
                    false,
                ),
                _ => (String::new(), Fit::Fill, View::default(), false),
            },
        })
        .collect()
}

/// The preview picture of the Wallpaper Engine wallpaper chosen for the
/// screen `id`.
fn engine_preview(s: &Settings, id: &str) -> Option<String> {
    let file = s.desktop.engine.as_ref()?.path_for(id);
    if file.is_empty() {
        return None;
    }
    super::desktop_engine::preview_of(file)
}

/// No choice yet.
fn nothing() -> DesktopBackground {
    DesktopBackground {
        path: String::new(),
        fit: Fit::Fill,
        screens: Vec::new(),
        view: None,
        views: Vec::new(),
    }
}

/// The choice the rows of `source` change. Before a picture is chosen here
/// that is the one Windows shows (none when it shows none: the rows are
/// greyed then); before a video, what the first one chosen takes.
fn chosen_for(s: &mut Settings, source: Source) -> Option<&mut DesktopBackground> {
    match source {
        Source::WallpaperEngine => s.desktop.engine.as_mut(),
        Source::Video => Some(chosen_video(s)),
        // Its fit is kept with the picture's.
        Source::Slideshow => Some(s.desktop_background.get_or_insert_with(nothing)),
        Source::Picture => {
            if !desktop::picture_chosen(s) {
                s.desktop_background = Some(windows_picture()?);
            }
            s.desktop_background.as_mut()
        }
    }
}

/// The picture Windows shows, as last read.
fn windows_picture() -> Option<DesktopBackground> {
    STATE.with(|s| s.borrow().shows.as_ref().and_then(desktop::shown_picture))
}

/// The Wallpaper Engine wallpaper chosen (its `project.json`) goes where
/// the screens' choice says.
pub(super) fn choose_engine(file: String) {
    let (each, screen, screens) = STATE.with(|s| {
        let s = s.borrow();
        (s.each, s.screen, s.screens.clone().unwrap_or_default())
    });
    save(move |s| {
        s.desktop.source = Some(Source::WallpaperEngine);
        s.video_wallpaper_enabled = false;
        let ids: Vec<String> = screens.iter().map(|x| x.id.clone()).collect();
        let e = s.desktop.engine.get_or_insert_with(nothing);
        let one_each = (each || !e.screens.is_empty()) && ids.len() > 1;
        match ids.get(screen).filter(|_| one_each) {
            Some(id) => e.set_screen(id, file, &ids),
            None => {
                e.path = file;
                e.screens.clear();
            }
        }
    });
    rebuild_later();
}

/// The video's choice, made from 0.1.0's video choices the first time.
fn chosen_video(s: &mut Settings) -> &mut DesktopBackground {
    if s.desktop.video.is_none() {
        s.desktop.video = desktop::video(s);
    }
    s.desktop.video.get_or_insert_with(nothing)
}

/// An album's first picture, by name.
fn first_picture(album: &str) -> Option<String> {
    crate::there::first_picture(album, rebuild_later)
}

/// Whether the file `path` is there (one on another computer is, until it
/// says that it isn't: the page is made again then).
fn is_there(path: &str) -> bool {
    crate::there::file(path, rebuild_later)
}

/// Draws the preview again as `s` has it.
fn redraw(shown: &Shown, s: &Settings) {
    let size = shown.stage.size();
    let (screens, shows) = STATE.with(|st| {
        let st = st.borrow();
        (st.screens.clone().unwrap_or_default(), st.shows.clone())
    });
    let places = layout(&screens, size);
    let Some(all) = union(&screens) else {
        return;
    };
    let scale = shown.scale;
    let adjust = Adjust::of(s);
    let mut drawn = Vec::new();
    let mut playing = Vec::new();
    let mut paths = Vec::new();
    for ((x, (path, fit, view, adjusted)), place) in screens
        .iter()
        .zip(preview_of(s, &screens, shows.as_ref()))
        .zip(places)
    {
        want_thumb(&path);
        let out = (
            ((place[2] * scale).round() as u32).max(1),
            ((place[3] * scale).round() as u32).max(1),
        );
        let rgb = match thumb(&path) {
            Some(t) => {
                let made = compose(&t.rgb, t.size, fit, view, x.rect, all, out);
                if adjusted && !adjust.none() {
                    // The blur goes with the width, as on the screen.
                    crate::desktop_copy::adjusted(made, adjust)
                } else {
                    made
                }
            }
            None => RgbImage::from_pixel(out.0, out.1, image::Rgb([0, 0, 0])),
        };
        drawn.push((place, Rc::new(pixels(&rgb))));
        playing.push(vanta_core::desktop_background::is_video(&path));
        paths.push(path);
    }
    *shown.paths.borrow_mut() = paths;
    *shown.drawn.borrow_mut() = drawn;
    *shown.playing.borrow_mut() = playing;
    if let Err(e) = shown.stage.repaint() {
        crate::log::error("desktop", &e);
    }
}

// ------------------------------------------------------------ the page

pub fn content() -> Content {
    Rc::new(|b, frames: &Making, index: &mut Index<Spot>| {
        let page = pages::desktop();
        match frames.get(page) {
            Some(frame) => build(b, frame, page, index),
            None => Ok(()),
        }
    })
}

/// A row of `name` with `caption`, ending in `control`.
pub(super) fn row(
    b: &mut Builder,
    name: &str,
    caption: Option<&str>,
    control: Trailing,
) -> WinResult<SettingRow> {
    let cx = Rc::clone(b.cx());
    SettingRow::new(&cx, b.tree(), None, tr(name), caption.map(tr), control)
}

fn select(b: &mut Builder, name: &str, options: &[&str], chosen: usize) -> WinResult<Select> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let names: Vec<String> = options.iter().map(|o| tr(o).to_owned()).collect();
    Select::new(&cx, &layer, b.tree(), tr(name), &names, Some(chosen))
}

fn slider(
    b: &mut Builder,
    name: &str,
    min: f64,
    max: f64,
    value: f64,
    step: f64,
) -> WinResult<Slider> {
    let cx = Rc::clone(b.cx());
    Slider::new(
        &cx,
        b.tree(),
        tr(name),
        Range {
            min,
            max,
            value: value.clamp(min, max),
            step,
        },
    )
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

/// The picture chosen goes where the screens' choice says.
fn choose_picture(path: String) {
    let (each, screen, screens, first) = STATE.with(|s| {
        let s = s.borrow();
        let first = match &s.shows {
            Some(Value::Desktop { pictures, .. }) => pictures.first().map(|(_, p)| p.clone()),
            _ => None,
        };
        (
            s.each,
            s.screen,
            s.screens.clone().unwrap_or_default(),
            first,
        )
    });
    save(move |s| {
        s.desktop.source = Some(Source::Picture);
        s.video_wallpaper_enabled = false;
        let ids: Vec<String> = screens.iter().map(|x| x.id.clone()).collect();
        let bg = s.desktop_background.get_or_insert_with(nothing);
        // The first one chosen here: the other screens keep Windows' own.
        if bg.paths().next().is_none() {
            bg.path = first.unwrap_or_else(|| path.clone());
        }
        let one_each = (each || !bg.screens.is_empty()) && ids.len() > 1;
        match ids.get(screen).filter(|_| one_each) {
            Some(id) => bg.set_screen(id, path, &ids),
            None => {
                bg.path = path;
                bg.screens.clear();
            }
        }
        if vanta_core::desktop_background::is_video(&bg.path) {
            bg.path.clear();
        }
    });
    rebuild_later();
}

/// The video chosen goes where the screens' choice says.
fn choose_video(path: String) {
    let (each, screen, screens) = STATE.with(|s| {
        let s = s.borrow();
        (s.each, s.screen, s.screens.clone().unwrap_or_default())
    });
    save(move |s| {
        s.desktop.source = Some(Source::Video);
        s.video_wallpaper_enabled = false;
        let ids: Vec<String> = screens.iter().map(|x| x.id.clone()).collect();
        let v = chosen_video(s);
        let one_each = (each || !v.screens.is_empty()) && ids.len() > 1 && v.fit != Fit::Span;
        match ids.get(screen).filter(|_| one_each) {
            Some(id) => v.set_screen(id, path, &ids),
            None => {
                v.path = path;
                v.screens.clear();
            }
        }
    });
    rebuild_later();
}

/// Asks for a picture, a video, or an album's folder, on a thread.
fn browse(what: Source) {
    let ui = STATE.with(|s| s.borrow().ui.upgrade());
    let Some(poster) = ui.and_then(|u| u.poster().ok()) else {
        return;
    };
    let owner = Owner::clicked();
    let started = std::thread::Builder::new()
        .name("vanta-desktop-browse".into())
        .spawn(move || {
            let chosen = file_dialog::over(owner, |d| match what {
                Source::Video => d
                    .set_title(tr("Choose a video"))
                    .add_filter(file_dialog::kind(tr("Videos")), &VIDEOS)
                    .pick_file(),
                Source::Slideshow => d.set_title(tr("Choose an album")).pick_folder(),
                _ => d
                    .set_title(tr("Choose a picture"))
                    .add_filter(file_dialog::kind(tr("Pictures")), &PICTURES)
                    .pick_file(),
            });
            let Some(chosen) = chosen else {
                return;
            };
            let chosen = chosen.display().to_string();
            poster.post(move || match what {
                Source::Video => choose_video(chosen),
                Source::Slideshow => {
                    save(move |s| {
                        s.desktop.source = Some(Source::Slideshow);
                        s.desktop.album = chosen;
                    });
                    rebuild_later();
                }
                _ => choose_picture(chosen),
            });
        });
    if let Err(e) = started {
        crate::log::error("desktop", &e);
    }
}

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> WinResult<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(&cx.ui));
    if STATE.with(|s| s.borrow().screens.is_none()) {
        read_windows();
    }
    let s = settings();
    let (screens, recent, applied, failed, each, screen) = STATE.with(|st| {
        let st = st.borrow();
        (
            st.screens.clone().unwrap_or_default(),
            st.recent.clone(),
            st.applied,
            st.failed.clone(),
            st.each,
            st.screen,
        )
    });
    let source = desktop::source(&s).unwrap_or_else(|| {
        let sliding = STATE.with(|st| {
            matches!(
                st.borrow().shows,
                Some(Value::Desktop {
                    slideshow: Some(_),
                    ..
                })
            )
        });
        if sliding {
            Source::Slideshow
        } else {
            Source::Picture
        }
    });
    let video = source == Source::Video;
    let engine = source == Source::WallpaperEngine;
    // The rows show the picture's choice, the video's, or Wallpaper
    // Engine's.
    let bg = if video {
        s.desktop.video.clone().or_else(|| desktop::video(&s))
    } else if engine {
        s.desktop.engine.clone()
    } else {
        s.desktop_background.clone()
    };
    // Before a picture is chosen here, the rows change the one Windows
    // shows, from the fit it has.
    let unchosen = source == Source::Picture && !desktop::picture_chosen(&s);
    let windows_own = unchosen.then(windows_picture).flatten();
    let fit = if unchosen {
        windows_own.as_ref().map_or(Fit::Fill, |b| match b.fit {
            // One picture across one screen fills it.
            Fit::Span if screens.len() < 2 => Fit::Fill,
            f => f,
        })
    } else {
        bg.as_ref().map_or(Fit::Fill, |b| b.fit)
    };
    // Rows with nothing to change yet are greyed and say what to choose.
    let waits = if unchosen && windows_own.is_none() {
        Some("Choose a picture first.")
    } else if source == Source::Slideshow && s.desktop.album.is_empty() {
        Some("Choose an album first.")
    } else {
        None
    };

    // The preview above the options.
    let stage = frame.stage(b, tr("Preview of your screens"))?;

    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(GROUP_GAP)),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    if let Some(why) = &failed {
        let text = format!("{} {why}", tr("Windows did not take the background."));
        let banner = Banner::new(&cx, b.tree(), Tone::Warn, &text, None)?;
        b.tree().append(column, banner.node());
        b.live(banner);
    }
    if video {
        // The page hears when the player gives a video up.
        if let Ok(poster) = cx.ui.poster() {
            crate::video_supervisor::on_failed(move || {
                poster.post(rebuild);
            });
        }
        let files: Vec<String> = bg
            .as_ref()
            .map(|b| b.paths().map(str::to_owned).collect())
            .unwrap_or_default();
        let unplayable = crate::video_supervisor::failed();
        let problem = if files.iter().any(|f| !is_there(f)) {
            Some("The video is not there any more. Choose it again.")
        } else if files.iter().any(|f| unplayable.contains(f)) {
            Some("Windows could not play this video. Choose another.")
        } else {
            None
        };
        if let Some(text) = problem {
            let banner = Banner::new(&cx, b.tree(), Tone::Warn, tr(text), None)?;
            b.tree().append(column, banner.node());
            b.live(banner);
        }
    }

    let mut spots: Vec<(&'static str, SettingRow, Option<NodeId>)> = Vec::new();
    let mut rows = Vec::new();

    // What the background is.
    let kind = select(
        b,
        "Personalize your background",
        &SOURCES.map(|(_, n)| n),
        SOURCES.iter().position(|(x, _)| *x == source).unwrap_or(0),
    )?;
    kind.on_change(|i| {
        let Some(&(chosen, _)) = SOURCES.get(i) else {
            return;
        };
        save(move |s| {
            s.desktop.source = Some(chosen);
            if chosen != Source::Video {
                s.video_wallpaper_enabled = false;
            }
        });
        rebuild_later();
    });
    let r = row(
        b,
        "Personalize your background",
        Some("What your desktop shows."),
        Trailing::Control(kind.node()),
    )?;
    spots.push(("Personalize your background", r.clone(), Some(kind.node())));
    rows.push(r);
    b.live(kind);

    // The screens, when there is more than one.
    let several = screens.len() > 1;
    let each_now = several && (each || bg.as_ref().is_some_and(|b| !b.screens.is_empty()));
    // The Wallpaper Engine wallpaper on the screen the page chooses for.
    let engine_file = if engine {
        let on = screens
            .get(if each_now { screen } else { 0 })
            .map_or("", |x| x.id.as_str());
        bg.as_ref().map_or("", |b| b.path_for(on)).to_owned()
    } else {
        String::new()
    };
    // A Wallpaper Engine choice (`07` P3.3): the videos VANTA plays for
    // it, and whether Wallpaper Engine shows the rest.
    let (engine_videos, engine_others) = if engine {
        let ids: Vec<String> = screens.iter().map(|x| x.id.clone()).collect();
        let videos: Vec<String> = desktop::players(&s, &ids)
            .into_iter()
            .map(|(_, path)| path)
            .collect();
        (videos, !desktop::engine_asks(&s, &ids).0.is_empty())
    } else {
        (Vec::new(), false)
    };
    if several && source != Source::Slideshow {
        let mode = if fit == Fit::Span {
            ACROSS
        } else if each_now {
            EACH
        } else {
            SAME
        };
        // Wallpaper Engine's wallpapers go on a screen each.
        let modes = if engine {
            &SCREENS[..ACROSS]
        } else {
            &SCREENS[..]
        };
        let how = select(b, "Screens", modes, mode.min(modes.len() - 1))?;
        how.on_change(move |i| {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.each = i == EACH;
                s.screen = 0;
            });
            save(move |s| {
                if let Some(bg) = chosen_for(s, source) {
                    if i != EACH {
                        let first = bg.screens.first().map(|p| p.path.clone());
                        if let Some(p) = first {
                            bg.path = p;
                        }
                        bg.screens.clear();
                    }
                    if i == ACROSS {
                        bg.fit = Fit::Span;
                    } else if bg.fit == Fit::Span {
                        bg.fit = Fit::Fill;
                    }
                }
            });
            rebuild_later();
        });
        how.set_enabled(waits.is_none())?;
        let r = row(
            b,
            "Screens",
            Some(if let Some(why) = waits {
                why
            } else if video {
                "One video on every screen, one each, or one across them all."
            } else if engine {
                "One wallpaper on every screen, or one each."
            } else {
                "One picture on every screen, one each, or one across them all."
            }),
            Trailing::Control(how.node()),
        )?;
        r.set_enabled(waits.is_none())?;
        spots.push(("Screens", r.clone(), Some(how.node())));
        rows.push(r);
        b.live(how);
        if each_now {
            let names: Vec<String> = (1..=screens.len())
                .map(|n| crate::i18n::trf("Screen {}", &[&n]))
                .collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let layer = b.layer().clone();
            let owned: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
            let which = Select::new(
                &cx,
                &layer,
                b.tree(),
                tr("Screen"),
                &owned,
                Some(screen.min(screens.len() - 1)),
            )?;
            // Every row below shows and changes this screen's choice.
            which.on_change(|i| {
                STATE.with(|s| s.borrow_mut().screen = i);
                rebuild_later();
            });
            let r = row(
                b,
                "Screen",
                Some(if video {
                    "The screen a video you choose goes on, counted from the left."
                } else {
                    "The screen a picture you choose goes on, counted from the left."
                }),
                Trailing::Control(which.node()),
            )?;
            rows.push(r);
            b.live(which);
        }
    }

    let mut recent_pictures = Vec::new();
    if source == Source::Picture {
        // Windows' recent pictures, each a tile to choose.
        if !recent.is_empty() {
            let line = b.tree().add(
                Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
                Props::default(),
            );
            let chosen = bg.as_ref().map(|b| b.path.clone()).unwrap_or_default();
            for path in recent.iter().take(RECENT_MOST) {
                let tile = Tile::new(&cx, b.tree(), &file_name(path), 0.0)?
                    .rounded(vanta_ui::tokens::radius::SM)
                    .inset(b.tree(), 0.0);
                let picture =
                    Picture::sized(&cx, b.tree(), RECENT_WIDTH, RECENT_WIDTH * 9.0 / 16.0);
                b.tree().append(tile.content(), picture.node());
                if let Some(t) = thumb(path) {
                    picture.set_pixels(Some(Rc::new(pixels(&cover(&t.rgb, (16, 9), 160)))))?;
                } else {
                    want_thumb(path);
                }
                tile.set_chosen(*path == chosen)?;
                let p = path.clone();
                tile.on_invoke(move || choose_picture(p.clone()));
                b.tree().append(line, tile.node());
                recent_pictures.push((path.clone(), picture.clone()));
                b.live(tile);
                b.live(picture);
            }
            let r = row(
                b,
                "Recent pictures",
                Some("The last pictures Windows showed."),
                Trailing::Control(line),
            )?
            .wrap(b.tree());
            spots.push(("Recent pictures", r.clone(), None));
            rows.push(r);
        }
        let browse_button = Button::new(&cx, b.tree(), tr("Browse…"), Variant::Secondary)?
            .describe(tr("Choose a picture"));
        browse_button.on_invoke(|| browse(Source::Picture));
        let now = bg
            .as_ref()
            .map(|b| file_name(b.path_for(screens.get(screen).map_or("", |x| x.id.as_str()))))
            .filter(|n| !n.is_empty());
        let caption = now.unwrap_or_else(|| tr("A picture of yours, on the desktop.").to_owned());
        let cx2 = Rc::clone(&cx);
        let r = SettingRow::new(
            &cx2,
            b.tree(),
            None,
            tr("Choose a picture"),
            Some(&caption),
            Trailing::Control(browse_button.node()),
        )?;
        spots.push(("Choose a picture", r.clone(), Some(browse_button.node())));
        rows.push(r);
        b.live(browse_button);
    } else if video {
        let browse_button = Button::new(&cx, b.tree(), tr("Browse…"), Variant::Secondary)?
            .describe(tr("Choose a video"));
        browse_button.on_invoke(|| browse(Source::Video));
        let now = bg
            .as_ref()
            .map(|b| file_name(b.path_for(screens.get(screen).map_or("", |x| x.id.as_str()))))
            .filter(|n| !n.is_empty());
        let caption =
            now.unwrap_or_else(|| tr("A video of yours, behind the desktop icons.").to_owned());
        let r = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Choose a video"),
            Some(&caption),
            Trailing::Control(browse_button.node()),
        )?;
        spots.push(("Choose a video", r.clone(), Some(browse_button.node())));
        rows.push(r);
        b.live(browse_button);
    } else if engine {
        // The wallpaper chosen from the library below (`07` P3.2).
        rows.extend(super::desktop_engine::chosen_rows(
            b,
            &s,
            &engine_file,
            &mut spots,
        )?);
    } else {
        let browse_button = Button::new(&cx, b.tree(), tr("Browse…"), Variant::Secondary)?
            .describe(tr("Choose an album"));
        browse_button.on_invoke(|| browse(Source::Slideshow));
        let caption = if s.desktop.album.is_empty() {
            tr("A folder of pictures. They show as they are, without dim, blur or tint.").to_owned()
        } else {
            format!(
                "{} {}",
                file_name(&s.desktop.album),
                tr("Its pictures show as they are, without dim, blur or tint.")
            )
        };
        let r = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Album"),
            Some(&caption),
            Trailing::Control(browse_button.node()),
        )?;
        spots.push(("Album", r.clone(), Some(browse_button.node())));
        rows.push(r);
        b.live(browse_button);
        let at = INTERVALS
            .iter()
            .position(|i| *i == s.desktop.interval)
            .unwrap_or(2);
        let every = select(b, "Change picture every", &EVERY, at)?;
        // An album kept from before Put back is the slideshow again.
        every.on_change(|i| {
            save(move |s| {
                s.desktop.source = Some(Source::Slideshow);
                s.desktop.interval = INTERVALS[i.min(INTERVALS.len() - 1)];
            });
        });
        every.set_enabled(waits.is_none())?;
        let r = row(
            b,
            "Change picture every",
            waits,
            Trailing::Control(every.node()),
        )?;
        r.set_enabled(waits.is_none())?;
        spots.push(("Change picture every", r.clone(), Some(every.node())));
        rows.push(r);
        b.live(every);
        let shuffle = Toggle::new(&cx, b.tree(), "")?.on(s.desktop.shuffle);
        shuffle.on_change(|on| {
            save(move |s| {
                s.desktop.source = Some(Source::Slideshow);
                s.desktop.shuffle = on;
            });
        });
        let r = row(
            b,
            "Shuffle the picture order",
            waits,
            Trailing::Toggle(shuffle.clone()),
        )?;
        r.set_enabled(waits.is_none())?;
        spots.push(("Shuffle the picture order", r.clone(), Some(shuffle.node())));
        rows.push(r);
    }

    // The fit (Span is "Across all screens"; Custom for a picture only).
    let fits: Vec<(Fit, &str)> = FITS
        .iter()
        .copied()
        .filter(|(f, _)| match source {
            Source::Picture => true,
            // Windows' video players offer neither.
            Source::Video => !matches!(f, Fit::Custom | Fit::Tile),
            _ => *f != Fit::Custom,
        })
        .collect();
    if fit != Fit::Span && !engine {
        let at = fits.iter().position(|(f, _)| *f == fit).unwrap_or(0);
        let names: Vec<&str> = fits.iter().map(|(_, n)| *n).collect();
        let how = select(b, "Choose a fit", &names, at)?;
        let fits2 = fits.clone();
        how.on_change(move |i| {
            let Some(&(f, _)) = fits2.get(i) else {
                return;
            };
            save(move |s| {
                if let Some(bg) = chosen_for(s, source) {
                    bg.fit = f;
                    // What the page shows is what the fit is for (an album
                    // kept from before Put back is the slideshow again).
                    s.desktop.source = Some(source);
                }
            });
            rebuild_later();
        });
        how.set_enabled(waits.is_none())?;
        let r = row(b, "Choose a fit", waits, Trailing::Control(how.node()))?;
        r.set_enabled(waits.is_none())?;
        spots.push(("Choose a fit", r.clone(), Some(how.node())));
        rows.push(r);
        b.live(how);
    }
    let mut framing = Vec::new();
    if source == Source::Picture && fit == Fit::Custom {
        let target = screens
            .get(screen)
            .filter(|_| each_now)
            .map(|x| x.id.clone());
        let view = bg
            .as_ref()
            .map(|b| {
                target
                    .as_deref()
                    .map_or_else(|| b.view.unwrap_or_default(), |t| b.view_for(t))
            })
            .unwrap_or_default();
        for (name, min, max, value, which) in [
            ("Zoom", 100.0, 400.0, f64::from(view.zoom) * 100.0, 0),
            (
                "Left and right",
                -100.0,
                100.0,
                f64::from(view.x) * 100.0,
                1,
            ),
            ("Up and down", -100.0, 100.0, f64::from(view.y) * 100.0, 2),
        ] {
            let sl = slider(b, name, min, max, value, 1.0)?.format(|v| format!("{v:.0} %"));
            let t = target.clone();
            let set = move |v: f64, s: &mut Settings| {
                if let Some(bg) = s.desktop_background.as_mut() {
                    let mut now = t
                        .as_deref()
                        .map_or_else(|| bg.view.unwrap_or_default(), |id| bg.view_for(id));
                    let v = (v / 100.0) as f32;
                    match which {
                        0 => now.zoom = v,
                        1 => now.x = v,
                        _ => now.y = v,
                    }
                    bg.set_view(t.as_deref(), now);
                }
            };
            let live = set.clone();
            sl.on_change(move |v| {
                let mut s = settings();
                live(v, &mut s);
                if let Some(shown) = SHOWN.with(|x| x.borrow().upgrade()) {
                    redraw(&shown, &s);
                }
            });
            sl.on_settle(move |v| save(|s| set(v, s)));
            let r = row(b, name, None, Trailing::Control(sl.node()))?;
            framing.push(r);
            b.live(sl);
        }
    }
    rows.extend(framing);
    if source == Source::Picture {
        let full = Toggle::new(&cx, b.tree(), "")?.on(s.wallpaper_full_quality);
        full.on_change(|on| save(move |s| s.wallpaper_full_quality = on));
        // It is about the picture VANTA gives Windows: none until one is
        // chosen here.
        let r = row(
            b,
            "Full quality",
            Some(if unchosen {
                "Choose a picture first."
            } else {
                "Windows otherwise saves a photo again at 85 %, which blurs fine detail."
            }),
            Trailing::Toggle(full.clone()),
        )?;
        r.set_enabled(!unchosen)?;
        spots.push(("Full quality", r.clone(), Some(full.node())));
        rows.push(r);
    }
    if video || !engine_videos.is_empty() {
        // Off at first (`07`: muted by default).
        let sound = Toggle::new(&cx, b.tree(), "")?.on(!s.video_wallpaper_muted);
        sound.on_change(|on| {
            save(move |s| s.video_wallpaper_muted = !on);
            rebuild_later();
        });
        let r = row(
            b,
            "Play its sound",
            Some("The video's own sound; off at first."),
            Trailing::Toggle(sound.clone()),
        )?;
        spots.push(("Play its sound", r.clone(), Some(sound.node())));
        rows.push(r);
        if !s.video_wallpaper_muted {
            let volume = slider(
                b,
                "Volume",
                0.0,
                100.0,
                s.video_wallpaper_volume * 100.0,
                1.0,
            )?
            .format(|v| format!("{v:.0} %"));
            // Nothing on the preview changes with it.
            volume.on_settle(|v| save(move |s| s.video_wallpaper_volume = v / 100.0));
            let r = row(
                b,
                "Volume",
                Some("How loud it plays, within Windows' own volume."),
                Trailing::Control(volume.node()),
            )?;
            spots.push(("Volume", r.clone(), Some(volume.node())));
            rows.push(r);
            b.live(volume);
        }
    }
    let background_rows = rows;

    // The adjustments, on a picture or the video once one is chosen.
    let mut adjust_rows = Vec::new();
    if !matches!(source, Source::Slideshow | Source::WallpaperEngine)
        && bg.as_ref().is_some_and(|b| b.paths().next().is_some())
    {
        let rows = &mut adjust_rows;
        let adjust = Adjust::of(&s);
        let dim = slider(
            b,
            "Dim",
            0.0,
            f64::from(MOST_DIM) * 100.0,
            f64::from(adjust.dim) * 100.0,
            1.0,
        )?
        .format(|v| format!("{v:.0} %"));
        live_slider(&dim, |v, s| s.picture_dim = v / 100.0);
        let r = row(
            b,
            "Dim",
            Some("Darker, so the icons stay easy to read."),
            Trailing::Control(dim.node()),
        )?;
        spots.push(("Dim", r.clone(), Some(dim.node())));
        rows.push(r);
        b.live(dim);
        let blur = slider(
            b,
            "Blur",
            0.0,
            f64::from(MOST_BLUR),
            f64::from(s.desktop.blur),
            1.0,
        )?
        .format(|v| format!("{v:.0} px"));
        live_slider(&blur, |v, s| s.desktop.blur = v as f32);
        let r = row(
            b,
            "Blur",
            Some("Softens the background behind the icons."),
            Trailing::Control(blur.node()),
        )?;
        spots.push(("Blur", r.clone(), Some(blur.node())));
        rows.push(r);
        b.live(blur);
        let on = Toggle::new(&cx, b.tree(), "")?.on(s.desktop.tint.is_some());
        on.on_change(|on| {
            save(move |s| s.desktop.tint = on.then_some(COLOURS[0].0));
            rebuild_later();
        });
        let r = row(
            b,
            "Tint",
            Some("A colour laid over the background."),
            Trailing::Toggle(on.clone()),
        )?;
        spots.push(("Tint", r.clone(), Some(on.node())));
        rows.push(r);
        // Its colour and strength once it is on.
        if s.desktop.tint.is_some() {
            let tint = super::aesthetics_look::swatches(b, "Colour", &COLOURS, None)?;
            tint.select(super::aesthetics_look::swatch_at(
                &COLOURS,
                s.desktop.tint,
                false,
            ))?;
            tint.on_change(|i| {
                if let Some(c) = super::aesthetics_look::swatch_colour(&COLOURS, i, false) {
                    save(move |s| s.desktop.tint = Some(c));
                    rebuild_later();
                }
            });
            let r = row(b, "Colour", None, Trailing::Control(tint.node()))?.wrap(b.tree());
            rows.push(r);
            b.live(tint);
            let amount = slider(
                b,
                "Tint strength",
                0.0,
                f64::from(MOST_TINT) * 100.0,
                f64::from(s.desktop.tint_amount) * 100.0,
                1.0,
            )?
            .format(|v| format!("{v:.0} %"));
            live_slider(&amount, |v, s| s.desktop.tint_amount = (v / 100.0) as f32);
            let r = row(
                b,
                "Tint strength",
                Some("How much of the colour shows over the desktop"),
                Trailing::Control(amount.node()),
            )?;
            spots.push(("Tint strength", r.clone(), Some(amount.node())));
            rows.push(r);
            b.live(amount);
        }
    }

    // When the video pauses by itself (`07` P3.4), once one is chosen.
    let pause_rows = if video && bg.as_ref().is_some_and(|b| b.paths().next().is_some()) {
        smart_pause(b, &s, &mut spots)?
    } else if engine_others || !engine_videos.is_empty() {
        // Wallpaper Engine's wallpapers pause with it (`-control pause`).
        smart_pause(b, &s, &mut spots)?
    } else {
        Vec::new()
    };
    // How it is drawn (`07` P3.5), as the videos chosen have it.
    let quality_rows = if video {
        let paths: Vec<String> = bg
            .iter()
            .flat_map(DesktopBackground::paths)
            .map(str::to_owned)
            .collect();
        quality(b, &s, &paths, &mut spots)?
    } else if engine {
        let mut rows = if engine_videos.is_empty() {
            Vec::new()
        } else {
            quality(b, &s, &engine_videos, &mut spots)?
        };
        // Its own wallpapers' are Wallpaper Engine's settings (`07` P3.5).
        if engine_others {
            rows.push(super::desktop_engine::own_settings(b, &mut spots)?);
        }
        rows
    } else {
        Vec::new()
    };

    // The way back.
    let back = Button::new(&cx, b.tree(), tr("Put back"), Variant::Secondary)?
        .describe(tr("Windows' own background"));
    // A video plays over Windows' picture, and so does Wallpaper Engine:
    // putting back stops it.
    let playing =
        !desktop::players(&s, &[]).is_empty() || !desktop::engine_asks(&s, &[]).0.is_empty();
    back.set_enabled((applied || playing) && !busy())?;
    STATE.with(|st| st.borrow_mut().built_busy = busy());
    back.on_invoke(put_back);
    let r = row(
        b,
        "Windows' own background",
        Some(if video {
            "Stops the video and shows what Windows showed before VANTA."
        } else {
            "What Windows showed before VANTA changed it."
        }),
        Trailing::Control(back.node()),
    )?;
    spots.push(("Windows' own background", r.clone(), Some(back.node())));
    b.live(back);
    let mut background_rows = background_rows;
    background_rows.push(r);
    group(b, column, "Background", background_rows)?;
    if engine {
        // The library (`07` P3.2).
        super::desktop_engine::build(b, column, &s, &engine_file)?;
    }
    if !adjust_rows.is_empty() {
        group(b, column, "Adjustments", adjust_rows)?;
    }
    if !pause_rows.is_empty() {
        group(b, column, "Smart pause", pause_rows)?;
    }
    if !quality_rows.is_empty() {
        group(b, column, "Quality", quality_rows)?;
    }
    // What the desktop shows over it (`07` P3.6).
    for (name, row, control) in super::clean_desktop::build(b, column, "Clean desktop", true)? {
        index.add(
            name,
            arabic(name),
            (PAGE, arabic(PAGE)),
            Spot {
                page,
                row,
                scroll: Some(frame.scroll().clone()),
                control: Some(control),
            },
        );
    }

    for (name, r, control) in spots {
        index.add(
            name,
            arabic(name),
            (PAGE, arabic(PAGE)),
            Spot {
                page,
                row: r.node(),
                scroll: Some(frame.scroll().clone()),
                control,
            },
        );
    }

    let shown = Rc::new(Shown {
        stage: stage.clone(),
        scale: cx.scale,
        recent: recent_pictures,
        paths: RefCell::default(),
        drawn: RefCell::default(),
        playing: RefCell::default(),
        target: (each_now && source != Source::Slideshow).then_some(screen),
    });
    {
        let weak = Rc::downgrade(&shown);
        let cx = Rc::downgrade(&cx);
        stage.paint(move |dc, _size| {
            let (Some(shown), Some(cx)) = (weak.upgrade(), cx.upgrade()) else {
                return Ok(());
            };
            let drawn = shown.drawn.borrow();
            for (place, pixels) in drawn.iter() {
                draw_pixels(dc, pixels, (place[0], place[1], place[2], place[3]))?;
            }
            let playing = shown.playing.borrow();
            marks(&cx, dc, &drawn, &playing, shown.target)?;
            Ok(())
        })?;
    }
    {
        let weak = Rc::downgrade(&shown);
        stage.on_size(move |_| {
            if let Some(shown) = weak.upgrade() {
                redraw(&shown, &settings());
            }
        });
    }
    redraw(&shown, &s);
    SHOWN.with(|x| *x.borrow_mut() = Rc::downgrade(&shown));
    b.keep(shown);
    Ok(())
}

/// The Smart pause rows (`07` P3.4): a switch for each reason, and the
/// level under the busy one while it is on.
fn smart_pause(
    b: &mut Builder,
    s: &Settings,
    spots: &mut Vec<(&'static str, SettingRow, Option<NodeId>)>,
) -> WinResult<Vec<SettingRow>> {
    type Set = fn(&mut Pause, bool);
    let cx = Rc::clone(b.cx());
    let now = desktop::pause(s);
    let switches: [(&'static str, Option<&'static str>, bool, Set); 7] = [
        // Its caption names the level, as it stands.
        ("While the PC is busy", None, now.busy, |p, on| p.busy = on),
        (
            "While a program is full screen",
            None,
            now.full_screen,
            |p, on| p.full_screen = on,
        ),
        (
            "While a game is running",
            Some("A game drawing over a whole screen, as the frame counter sees it."),
            now.game,
            |p, on| p.game = on,
        ),
        ("While on battery", None, now.battery, |p, on| {
            p.battery = on
        }),
        (
            "While Remote Desktop is used",
            Some("Windows used from another PC."),
            now.remote,
            |p, on| p.remote = on,
        ),
        (
            "While the screens are off",
            None,
            now.screen_off,
            |p, on| p.screen_off = on,
        ),
        (
            "While a maximised window covers it",
            Some("With several screens, only while each one has a window covering it."),
            now.covered,
            |p, on| p.covered = on,
        ),
    ];
    let mut rows = Vec::new();
    for (name, caption, on, set) in switches {
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(on);
        let busy = name == "While the PC is busy";
        toggle.on_change(move |on| {
            save(move |s| {
                let mut p = desktop::pause(s);
                set(&mut p, on);
                s.desktop.pause = Some(p);
            });
            // The level shows only while the busy switch is on.
            if busy {
                rebuild_later();
            }
        });
        let r = if busy {
            SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr(name),
                Some(&busier_than(now.above())),
                Trailing::Toggle(toggle.clone()),
            )?
        } else {
            row(b, name, caption, Trailing::Toggle(toggle.clone()))?
        };
        spots.push((name, r.clone(), Some(toggle.node())));
        // The plan's name finds the group.
        if busy {
            spots.push(("Smart pause", r.clone(), Some(toggle.node())));
        }
        rows.push(r.clone());
        if busy && on {
            let level = slider(
                b,
                "Busy level",
                f64::from(PAUSE_LEAST),
                f64::from(PAUSE_MOST),
                f64::from(now.above()),
                1.0,
            )?
            .format(|v| format!("{v:.0} %"))
            .default_value(f64::from(PAUSE_AT));
            // The busy row's caption follows the hand.
            let named = r.clone();
            level.on_change(move |v| {
                let _ = named.set_text(
                    tr("While the PC is busy"),
                    Some(&busier_than(v.round() as u8)),
                );
            });
            level.on_settle(|v| {
                save(move |s| {
                    let mut p = desktop::pause(s);
                    p.above = v
                        .round()
                        .clamp(f64::from(PAUSE_LEAST), f64::from(PAUSE_MOST))
                        as u8;
                    s.desktop.pause = Some(p);
                });
            });
            let r = row(b, "Busy level", None, Trailing::Control(level.node()))?;
            spots.push(("Busy level", r.clone(), Some(level.node())));
            rows.push(r);
            b.live(level);
        }
    }
    Ok(rows)
}

/// The busy switch's caption at the level `above`, %.
fn busier_than(above: u8) -> String {
    trf(
        "When the processor or the graphics card is busier than {} %, until both are below it again.",
        &[&above],
    )
}

/// The Quality rows (`07` P3.5), once the videos are read: the resolution
/// below the largest one's own, the frames drawn (standing at the video's
/// own rate until chosen), the power-saving card when the PC has one apart
/// from its high-performance card, HDR for an HDR video.
fn quality(
    b: &mut Builder,
    s: &Settings,
    paths: &[String],
    spots: &mut Vec<(&'static str, SettingRow, Option<NodeId>)>,
) -> WinResult<Vec<SettingRow>> {
    let mut seen = HashSet::new();
    let facts: Vec<Facts> = paths
        .iter()
        .filter(|p| seen.insert(p.as_str()))
        .filter_map(|p| facts_of(p))
        .collect();
    if facts.is_empty() {
        return Ok(Vec::new());
    }
    let cx = Rc::clone(b.cx());
    let now = s.desktop.quality;
    let mut rows = Vec::new();

    let own_lines = facts.iter().map(Facts::short).max().unwrap_or(0);
    let screens = STATE.with(|s| s.borrow().screens.clone().unwrap_or_default());
    let short = most_lines(own_lines, &screens);
    let below = desktop::lines_below(short);
    if !below.is_empty() {
        let lines: Vec<u32> = std::iter::once(0).chain(below).collect();
        let names: Vec<String> = lines
            .iter()
            .map(|l| {
                if *l == 0 {
                    trf("Native ({}p)", &[&short])
                } else {
                    format!("{l}p")
                }
            })
            .collect();
        let chosen = lines.iter().position(|l| *l == now.lines).unwrap_or(0);
        let layer = b.layer().clone();
        let pick = Select::new(
            &cx,
            &layer,
            b.tree(),
            tr("Resolution"),
            &names,
            Some(chosen),
        )?;
        pick.on_change(move |i| {
            if let Some(l) = lines.get(i).copied() {
                save(move |s| s.desktop.quality.lines = l);
            }
        });
        let r = row(
            b,
            "Resolution",
            Some("Plays the video at a lower resolution so the graphics card works less."),
            Trailing::Control(pick.node()),
        )?;
        spots.push(("Resolution", r.clone(), Some(pick.node())));
        spots.push(("Quality", r.clone(), Some(pick.node())));
        rows.push(r);
        b.live(pick);
    }

    // The video's own rate, as the slider's resting place: saved as 0.1.0's
    // "the video's own".
    let rate = facts.iter().map(|f| f.rate).fold(0.0, f64::max);
    let most = f64::from(MOST_FPS);
    let own = if rate > 0.0 {
        rate.round().clamp(1.0, most)
    } else {
        most
    };
    let value = match s.video_wallpaper_fps_cap {
        0 => own,
        cap => f64::from(cap.min(MOST_FPS)),
    };
    let frames = slider(b, "Frames drawn", 1.0, most, value, 1.0)?
        .format(|v| trf("{} a second", &[&(v.round() as u32)]))
        .default_value(own);
    frames.on_settle(move |v| {
        let v = v.round();
        let cap = if v == own { 0 } else { v as u32 };
        save(move |s| s.video_wallpaper_fps_cap = cap);
    });
    // The caption names what is drawn and follows the hand.
    let known = (rate > 0.0).then_some(own as u32);
    let several = facts.len() > 1;
    let r = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Frames drawn"),
        Some(&frames_say(value, known, several)),
        Trailing::Control(frames.node()),
    )?;
    let named = r.clone();
    frames.on_change(move |v| {
        let _ = named.set_text(tr("Frames drawn"), Some(&frames_say(v, known, several)));
    });
    spots.push(("Frames drawn", r.clone(), Some(frames.node())));
    spots.push(("FPS", r.clone(), Some(frames.node())));
    if rows.is_empty() {
        spots.push(("Quality", r.clone(), Some(frames.node())));
    }
    rows.push(r);
    b.live(frames);

    if let Some(name) = card() {
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(now.integrated);
        toggle.on_change(|on| save(move |s| s.desktop.quality.integrated = on));
        let r = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Use power-saving graphics"),
            Some(&trf(
                "Plays the video on {}, which uses less power and leaves the other card free.",
                &[&name],
            )),
            Trailing::Toggle(toggle.clone()),
        )?;
        spots.push(("Use power-saving graphics", r.clone(), Some(toggle.node())));
        spots.push((
            "Use the integrated graphics",
            r.clone(),
            Some(toggle.node()),
        ));
        rows.push(r);
    }

    if facts.iter().any(|f| f.hdr) {
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(now.hdr);
        toggle.on_change(|on| save(move |s| s.desktop.quality.hdr = on));
        let ids: Vec<String> = screens.iter().map(|x| x.id.clone()).collect();
        let shared = ids.len() > 1 && desktop::players(s, &ids).iter().any(|(on, _)| on.is_none());
        let r = row(
            b,
            "Play in HDR",
            Some(hdr_says(hdr_screens(), shared)),
            Trailing::Toggle(toggle.clone()),
        )?;
        spots.push(("Play in HDR", r.clone(), Some(toggle.node())));
        rows.push(r);
    }
    Ok(rows)
}

/// The most lines a video of `own` lines is drawn with on `screens`: each
/// screen's frames are never larger than that screen, a video across them
/// all too, so a cap at or above the largest one's lines changes nothing.
fn most_lines(own: u32, screens: &[Screen]) -> u32 {
    screens
        .iter()
        .map(|x| {
            let (w, h) = x.size();
            w.min(h).max(0) as u32
        })
        .max()
        .filter(|lines| *lines > 0)
        .map_or(own, |lines| own.min(lines))
}

/// The HDR switch's caption: whether it can now (`on`: a screen is in HDR
/// mode in Windows), and that a video several screens share (`shared`: one
/// player, one kind of frames) needs every one of them so.
fn hdr_says(on: bool, shared: bool) -> &'static str {
    if !on {
        "No screen has HDR on in Windows now, so the video shows in standard range (SDR)."
    } else if shared {
        "Shows the video in HDR only while Windows has HDR on for every screen it plays on."
    } else {
        "Shows the video in HDR on screens where Windows has HDR on."
    }
}

/// The Frames drawn caption at `v` a second, for one video with `own`
/// frames a second (`None`: not read) or `several`.
fn frames_say(v: f64, own: Option<u32>, several: bool) -> String {
    let v = v.round() as u32;
    match own {
        Some(own) if !several && v >= own => trf(
            "Draws all the video's {} frames a second; fewer use less power.",
            &[&own],
        ),
        Some(own) if !several => trf(
            "Draws {} of the video's {} frames a second; fewer use less power.",
            &[&v, &own],
        ),
        Some(own) if v >= own => {
            tr("Draws every frame of each video; fewer use less power.").to_owned()
        }
        None if v >= MOST_FPS => tr("Fewer frames use less power").to_owned(),
        _ => trf(
            "Draws at most {} frames a second; fewer use less power.",
            &[&v],
        ),
    }
}

/// A card of `rows` under its name, as the Tweaks page's groups.
pub(super) fn group(
    b: &mut Builder,
    column: NodeId,
    name: &str,
    rows: Vec<SettingRow>,
) -> WinResult<()> {
    let cx = Rc::clone(b.cx());
    let holder = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[2])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(column, holder);
    let label = Label::new(&cx, b.tree(), tr(name), Style::BODY_STRONG, TEXT_PRIMARY).heading();
    b.tree().append(holder, label.node());
    b.still(label);
    let card = SettingGroup::new(&cx, b.tree(), tr(name), rows)?;
    b.tree().append(holder, card.node());
    b.live(card);
    Ok(())
}

/// Each screen's edge on the preview and, with more than one, its number
/// at its top leading corner; the screen a picture goes on (`target`) is
/// ringed in the accent.
fn marks(
    cx: &Context,
    dc: &ID2D1DeviceContext,
    drawn: &[([f32; 4], Rc<Pixels>)],
    playing: &[bool],
    target: Option<usize>,
) -> WinResult<()> {
    const DISC: f32 = 20.0;
    for (p, _) in drawn
        .iter()
        .zip(playing)
        .filter(|(_, on)| **on)
        .map(|(d, _)| d)
    {
        play_mark(cx, dc, *p, DISC)?;
    }
    let edge = cx.colour(LINE_SUBTLE);
    let accent: Color = cx.accent;
    for (i, (p, _)) in drawn.iter().enumerate() {
        let chosen = target == Some(i);
        let rect = D2D_RECT_F {
            left: p[0],
            top: p[1],
            right: p[0] + p[2],
            bottom: p[1] + p[3],
        };
        // SAFETY: Direct2D calls on a context between BeginDraw and
        // EndDraw; each brush lives through the call that uses it.
        unsafe {
            let brush = dc.CreateSolidColorBrush(&d2d(if chosen { accent } else { edge }), None)?;
            let width = if chosen { 2.0 } else { 1.0 };
            let inset = width / 2.0;
            dc.DrawRectangle(
                &D2D_RECT_F {
                    left: rect.left + inset,
                    top: rect.top + inset,
                    right: rect.right - inset,
                    bottom: rect.bottom - inset,
                },
                &brush,
                width,
                None,
            );
        }
        if drawn.len() < 2 {
            continue;
        }
        let pad = space::SCALE[2];
        let x = if cx.rtl() {
            rect.right - pad - DISC / 2.0
        } else {
            rect.left + pad + DISC / 2.0
        };
        let y = rect.top + pad + DISC / 2.0;
        let (fill, ink) = if chosen {
            (accent, vanta_ui::tokens::text_on(accent))
        } else {
            (cx.colour(BG_RAISED), cx.colour(TEXT_PRIMARY))
        };
        // SAFETY: as above.
        unsafe {
            let brush = dc.CreateSolidColorBrush(&d2d(fill), None)?;
            dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x - DISC / 2.0,
                        top: y - DISC / 2.0,
                        right: x + DISC / 2.0,
                        bottom: y + DISC / 2.0,
                    },
                    radiusX: DISC / 2.0,
                    radiusY: DISC / 2.0,
                },
                &brush,
            );
        }
        centred(cx, dc, &(i + 1).to_string(), Style::CAPTION, ink, (x, y))?;
    }
    Ok(())
}

/// The mark of a screen that plays the video: a disc at its bottom
/// trailing corner (the number is at the top leading one) with a play
/// triangle, which points right in either direction, as media controls do.
fn play_mark(cx: &Context, dc: &ID2D1DeviceContext, p: [f32; 4], disc: f32) -> WinResult<()> {
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    };
    use windows_numerics::Vector2;
    let pad = space::SCALE[2];
    let x = if cx.rtl() {
        p[0] + pad + disc / 2.0
    } else {
        p[0] + p[2] - pad - disc / 2.0
    };
    let y = p[1] + p[3] - pad - disc / 2.0;
    // The triangle's middle a little right of the disc's, so it looks
    // centred.
    let (r, nudge) = (disc * 0.22, disc * 0.05);
    // SAFETY: Direct2D calls on a context between BeginDraw and EndDraw;
    // the sink is closed before the geometry is drawn.
    unsafe {
        let fill = dc.CreateSolidColorBrush(&d2d(cx.colour(BG_RAISED)), None)?;
        dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x - disc / 2.0,
                    top: y - disc / 2.0,
                    right: x + disc / 2.0,
                    bottom: y + disc / 2.0,
                },
                radiusX: disc / 2.0,
                radiusY: disc / 2.0,
            },
            &fill,
        );
        let path = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(
            Vector2 {
                X: x - r * 0.8 + nudge,
                Y: y - r,
            },
            D2D1_FIGURE_BEGIN_FILLED,
        );
        sink.AddLine(Vector2 {
            X: x + r + nudge,
            Y: y,
        });
        sink.AddLine(Vector2 {
            X: x - r * 0.8 + nudge,
            Y: y + r,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        let ink = dc.CreateSolidColorBrush(&d2d(cx.colour(TEXT_PRIMARY)), None)?;
        dc.FillGeometry(&path, &ink, None);
    }
    Ok(())
}

/// A slider that redraws the preview as it moves and saves (and applies)
/// when it settles.
fn live_slider(sl: &Slider, set: impl Fn(f64, &mut Settings) + Clone + 'static) {
    let live = set.clone();
    sl.on_change(move |v| {
        let mut s = settings();
        live(v, &mut s);
        if let Some(shown) = SHOWN.with(|x| x.borrow().upgrade()) {
            redraw(&shown, &s);
        }
    });
    sl.on_settle(move |v| save(|s| set(v, s)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frames_caption_names_what_is_drawn() {
        let own = |v: u32| {
            trf(
                "Draws all the video's {} frames a second; fewer use less power.",
                &[&v],
            )
        };
        let some = |v: u32, of: u32| {
            trf(
                "Draws {} of the video's {} frames a second; fewer use less power.",
                &[&v, &of],
            )
        };
        let most = |v: u32| {
            trf(
                "Draws at most {} frames a second; fewer use less power.",
                &[&v],
            )
        };
        // One video: all its frames at or above its rate, else how many of
        // them.
        assert_eq!(frames_say(60.0, Some(60), false), own(60));
        assert_eq!(frames_say(100.0, Some(60), false), own(60));
        assert_eq!(frames_say(30.0, Some(60), false), some(30, 60));
        // Several: every frame of each, or the cap.
        assert_eq!(
            frames_say(60.0, Some(60), true),
            tr("Draws every frame of each video; fewer use less power.")
        );
        assert_eq!(frames_say(24.0, Some(60), true), most(24));
        // A rate not read: the cap, or 0.1.0's words at the top.
        assert_eq!(
            frames_say(100.0, None, false),
            tr("Fewer frames use less power")
        );
        assert_eq!(frames_say(50.0, None, false), most(50));
    }

    /// Full quality is Windows' own number, which comes back as it was:
    /// none, or another one chosen elsewhere.
    #[test]
    fn full_quality_is_given_and_taken_back() {
        use vanta_core::ledger::{Hive, Ledger, Memory};
        let target = Target::Registry {
            hive: Hive::User,
            key: r"Control Panel\Desktop".into(),
            name: "JPEGImportQuality".into(),
        };
        for before in [Value::Missing, Value::dword(90)] {
            let name = format!("vanta-quality-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let mut windows = Memory::default();
            windows.state.insert(target.clone(), before.clone());
            let mut book = Ledger::open(&dir, &windows).unwrap();
            assert!(book.edit(&mut windows, &[quality_edit(true)]).is_empty());
            assert_eq!(windows.get(&target), Value::dword(100));
            assert!(book.edit(&mut windows, &[quality_edit(false)]).is_empty());
            assert_eq!(windows.get(&target), before);
            drop(book);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A library may ask for hundreds of pictures at once.
    #[test]
    fn a_few_threads_read_all_the_pictures() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc::channel;
        use std::sync::Arc;
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (done, all) = channel();
        for _ in 0..40 {
            let (now, most, done) = (Arc::clone(&now), Arc::clone(&most), done.clone());
            read_soon(
                false,
                Box::new(move || {
                    most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    now.fetch_sub(1, Ordering::SeqCst);
                    let _ = done.send(());
                }),
            );
        }
        for _ in 0..40 {
            all.recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
        }
        assert!(most.load(Ordering::SeqCst) <= READERS[0]);
    }

    /// The player keeps each screen's frames within that screen: two 1080p
    /// screens, one over the other, are not a 1920p one.
    #[test]
    fn the_resolutions_offered_are_the_largest_screens_not_all_of_them_joined() {
        let hd = screen([0, 0, 1920, 1080]);
        let below = screen([0, 1080, 1920, 2160]);
        assert_eq!(most_lines(2160, &[hd.clone(), below]), 1080);
        let large = screen([1920, 0, 5760, 2160]);
        assert_eq!(most_lines(2160, &[hd.clone(), large]), 2160);
        // Never more than the video's own; a portrait screen counts its
        // shorter side; no screen known, the video's own.
        assert_eq!(most_lines(720, &[hd]), 720);
        assert_eq!(most_lines(2160, &[screen([0, 0, 1440, 2560])]), 1440);
        assert_eq!(most_lines(2160, &[]), 2160);
    }

    #[test]
    fn a_video_several_screens_share_says_hdr_needs_them_all() {
        let one = hdr_says(true, false);
        let shared = hdr_says(true, true);
        assert!(shared.contains("every screen it plays on"), "{shared}");
        assert_ne!(one, shared);
        // With no screen in HDR mode, that comes first.
        assert_eq!(hdr_says(false, true), hdr_says(false, false));
    }

    fn screen(rect: [i32; 4]) -> Screen {
        Screen {
            id: format!("{rect:?}"),
            rect,
        }
    }

    /// A picture whose left half is red and right half blue.
    fn halves(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, _| {
            image::Rgb(if x < w / 2 { [255, 0, 0] } else { [0, 0, 255] })
        })
    }

    #[test]
    fn fit_leaves_bands_and_fill_covers() {
        let pic = halves(40, 10);
        let r = [0, 0, 100, 100];
        let fit = compose(&pic, (40, 10), Fit::Fit, View::default(), r, r, (10, 10));
        assert_eq!(fit.get_pixel(5, 0).0, [0, 0, 0], "a band above");
        assert_eq!(fit.get_pixel(1, 5).0, [255, 0, 0]);
        let fill = compose(&pic, (40, 10), Fit::Fill, View::default(), r, r, (10, 10));
        assert_ne!(fill.get_pixel(5, 0).0, [0, 0, 0], "no band");
    }

    #[test]
    fn span_lays_one_picture_across_the_screens() {
        let pic = halves(20, 10);
        let (left, right) = ([0, 0, 100, 100], [100, 0, 200, 100]);
        let all = [0, 0, 200, 100];
        let l = compose(
            &pic,
            (20, 10),
            Fit::Span,
            View::default(),
            left,
            all,
            (4, 4),
        );
        let r = compose(
            &pic,
            (20, 10),
            Fit::Span,
            View::default(),
            right,
            all,
            (4, 4),
        );
        assert_eq!(l.get_pixel(2, 2).0, [255, 0, 0]);
        assert_eq!(r.get_pixel(2, 2).0, [0, 0, 255]);
    }

    #[test]
    fn centre_and_tile_keep_the_pictures_own_size() {
        let pic = halves(10, 10);
        let r = [0, 0, 100, 100];
        let c = compose(
            &pic,
            (10, 10),
            Fit::Center,
            View::default(),
            r,
            r,
            (100, 100),
        );
        assert_eq!(c.get_pixel(10, 10).0, [0, 0, 0]);
        assert_eq!(c.get_pixel(46, 50).0, [255, 0, 0]);
        let t = compose(&pic, (10, 10), Fit::Tile, View::default(), r, r, (100, 100));
        assert_eq!(t.get_pixel(12, 3).0, [255, 0, 0]);
        assert_eq!(t.get_pixel(17, 3).0, [0, 0, 255]);
    }

    #[test]
    fn the_screens_keep_their_shape_and_order_in_the_stage() {
        let screens = [screen([0, 0, 1920, 1080]), screen([1920, 0, 3840, 1080])];
        let places = layout(&screens, (640.0, 360.0));
        assert_eq!(places.len(), 2);
        assert!(places[0][0] < places[1][0]);
        let ratio = places[0][2] / places[0][3];
        assert!((ratio - 16.0 / 9.0).abs() < 0.05, "{ratio}");
    }
}
