//! The Capture page's "Instant replay" group (`05` C5): whether the last
//! moments are kept, how long, when, and where they are until they are
//! saved.
//!
//! What it takes is said before it is taken: the most memory, or room on
//! the drive, that the length chosen can need with the videos the page is
//! set to ([`vanta_capture::protocol::place`]).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;

use vanta_capture::codec::busiest;
use vanta_capture::protocol::{bytes_per_sec, held, place, Keep, MIN_SECS};
use vanta_core::settings::Settings;
use vanta_core::shortcut::Action;
use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow};
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Context, Range, Widget};
use windows::core::Result;

use super::capture_apps::Of;
use super::capture_choice::{Choice, Rows};
use super::capture_files::{drive_of, pick_folder, warn, There};
use super::capture_page::{save, saved, Spots};
use super::capture_video::Pc;
use super::health_clean::bytes as size;
use super::weather_pop::isolated;
use super::{capture_sound, capture_video};
use crate::i18n::{tr, trf, trn};
use crate::recorder::State;
use crate::recorder_host;

/// The words the settings have for a replay in chosen apps, and for one
/// that always runs.
pub const ONLY_IN_APPS: &str = "apps";
pub const ALWAYS: &str = "always";

/// The lengths to choose from, seconds.
const LENGTHS: [u32; 10] = [15, 30, 60, 120, 180, 300, 600, 900, 1200, 1800];

/// When it runs: the settings' word, its name, what it means.
const WHEN: [(&str, &str, &str); 3] = [
    (
        "games",
        "In games",
        "Runs while a game that fills the screen is in front, and stops when you leave it. A game in a window is for “In chosen apps”.",
    ),
    (
        ONLY_IN_APPS,
        "In chosen apps",
        "Turn on the apps it runs for.",
    ),
    (
        ALWAYS,
        "Always",
        "The desktop too: whatever is on your screen can be in a clip.",
    ),
];

/// Where it is kept: the settings' word, its name.
const KEEPS: [(&str, &str); 3] = [
    ("auto", "Automatic"),
    ("memory", "Memory"),
    ("drive", "Drive"),
];

/// The least memory it can be given, MB, and the steps up from there.
const LEAST: u32 = 128;
const STEP: u32 = 128;

/// The apps it runs for.
static APPS: Choice = Choice {
    of: Of::Windows,
    asked: |s| s.capture_replay && WHEN[when_of(s)].0 == ONLY_IN_APPS,
    kept: |s| &mut s.capture_apps,
    on_is_kept: true,
    says: ["The replay runs for it", "No replay for it"],
    other: "Another app",
    another: "Another app for the replay",
    caption: "One that isn't open now.",
    title: "Choose an app for the replay",
    may: |_| true,
    first: None,
};

/// What a PC has for a replay.
#[derive(Debug, Clone, Default)]
pub struct Room {
    /// Its memory, bytes.
    pub memory: u64,
    /// The letters of its drives, those that stay in it.
    pub drives: Vec<char>,
}

thread_local! {
    static FAKE: RefCell<Option<Room>> = const { RefCell::new(None) };
}

/// Tests: the PC has this much, and Windows is not asked.
pub fn use_fake(room: Option<Room>) {
    FAKE.with(|f| *f.borrow_mut() = room);
}

fn room() -> Room {
    FAKE.with(|f| f.borrow().clone()).unwrap_or_else(|| Room {
        memory: memory_of_the_pc(),
        drives: vanta_health::drives::fixed_letters(),
    })
}

/// Read once: it does not change while the PC is on.
fn memory_of_the_pc() -> u64 {
    static RAM: OnceLock<u64> = OnceLock::new();
    *RAM.get_or_init(|| vanta_health::memory::usage().map_or(8 << 30, |u| u.total))
}

/// The most memory the replay may be given here: a quarter of the PC's, MB.
pub fn most_memory() -> u32 {
    let fake = FAKE.with(|f| f.borrow().as_ref().map(|r| r.memory));
    let memory = fake.unwrap_or_else(memory_of_the_pc);
    let quarter = u32::try_from((memory / 4) >> 20).unwrap_or(u32::MAX);
    (quarter / STEP * STEP).max(LEAST)
}

/// The memory it is given.
pub fn memory(s: &Settings) -> u32 {
    s.capture_memory_mb.clamp(LEAST, most_memory())
}

/// How long it is.
pub fn seconds(s: &Settings) -> u32 {
    let most = LENGTHS[LENGTHS.len() - 1];
    s.capture_seconds.clamp(MIN_SECS, most)
}

/// The folder for the replay's pieces: in the one that was chosen, or in
/// VANTA's own where there is no other drive to choose. With more than one
/// drive the user says which: none is written to unasked.
pub fn folder(s: &Settings) -> Option<PathBuf> {
    let chosen = s.capture_buffer_folder.trim();
    if !chosen.is_empty() {
        return Some(PathBuf::from(chosen).join("VANTA replay"));
    }
    if room().drives.len() > 1 {
        return None;
    }
    vanta_core::paths::local_dir().map(|own| own.join("replay"))
}

/// What the replay is kept in, as the settings have it.
pub fn keep(s: &Settings) -> Keep {
    Keep::parse(&s.capture_keep)
}

fn when_of(s: &Settings) -> usize {
    let word = s.capture_when.as_str();
    WHEN.iter().position(|(w, ..)| *w == word).unwrap_or(0)
}

/// A length in words.
fn length(secs: u32) -> String {
    if secs < 60 {
        trn("{} seconds", secs.into(), &[&secs])
    } else {
        let minutes = secs / 60;
        trn("{} minutes", minutes.into(), &[&minutes])
    }
}

/// The group's controls, set again from the settings after each change.
pub struct Controls {
    cx: Rc<Context>,
    group: SettingGroup,
    on: (SettingRow, Toggle),
    length: (SettingRow, Select),
    when: (SettingRow, Select),
    apps: Rows,
    keep: (SettingRow, Segmented),
    memory: (SettingRow, Slider),
    folder: SettingRow,
}

impl Controls {
    pub fn show(&self, s: &Settings) -> Result<()> {
        let secs = seconds(s);
        self.on.1.set_on(s.capture_replay)?;
        self.on.0.set_text(tr("Instant replay"), Some(&doing(s)))?;
        let failed = s.capture_replay && recorder_host::status().state == State::Failed;
        let note = failed.then(|| Note {
            level: Level::Warn,
            text: tr("The recorder doesn't start. Turn this off and on to try again.").to_owned(),
        });
        warn(&self.cx, &self.on.0, note);

        let keep = keep(s);
        let folder = folder(s);
        let drive = folder.as_deref().and_then(|f| drive_of(&self.cx, f));
        let there = folder.is_some() && drive != Some(There::Gone);
        let made = made(s, capture_video::pc().as_ref(), keep, there);
        let (row, select) = &self.length;
        select.set_chosen(LENGTHS.iter().position(|n| *n == secs))?;
        row.set_text(tr("Length"), Some(&made.says(secs)))?;

        let when = when_of(s);
        let (row, select) = &self.when;
        select.set_chosen(Some(when))?;
        let says = if WHEN[when].0 == ONLY_IN_APPS && self.apps.apps.is_empty() {
            "No app is open now. Open one and it is here, or choose it."
        } else {
            WHEN[when].2
        };
        row.set_text(tr("When it runs"), Some(tr(says)))?;
        self.apps.show(s)?;

        let (row, choice) = &self.keep;
        let i = KEEPS.iter().position(|(w, _)| *w == keep.name());
        choice.select(i.unwrap_or(0))?;
        let says = match keep {
            Keep::Auto => "In memory while it fits, on the drive when it does not.",
            Keep::Memory => "Nothing is written until you save a clip.",
            Keep::Drive => "Long replays without the memory. The drive is written to all the time.",
        };
        row.set_text(tr("Kept in"), Some(tr(says)))?;
        let mb = memory(s);
        let (row, slider) = &self.memory;
        slider.set_value(f64::from(mb))?;
        let (given, all) = (u64::from(mb) << 20, u64::from(most_memory()) << 20);
        let says = if given == all {
            trf(
                "{} at the most, a quarter of what this PC has.",
                &[&size(given)],
            )
        } else {
            trf(
                "{} at the most, of the {} this PC may give.",
                &[&size(given), &size(all)],
            )
        };
        row.set_text(tr("Memory for it"), Some(&says))?;
        let place = folder.map(|f| isolated(&f.display().to_string()));
        let says = match (place, drive) {
            (Some(place), Some(There::Free(free))) => {
                trf("{}, with {} free.", &[&place, &size(free)])
            }
            (Some(place), _) => place,
            (None, _) => tr("For replays that don't fit in memory.").to_owned(),
        };
        self.folder.set_text(tr("Folder on a drive"), Some(&says))?;
        // It is wanted, and cannot be used.
        let short = keep == Keep::Drive || made.seconds < secs;
        let text = match drive {
            Some(There::Gone) => Some("Its drive isn't connected: the replay is kept in memory."),
            None if !there && short => {
                Some("None is chosen yet: the replay is kept in memory, as far as it fits.")
            }
            _ => None,
        };
        let note = text.map(|text| Note {
            level: Level::Warn,
            text: tr(text).to_owned(),
        });
        warn(&self.cx, &self.folder, note);

        let on = s.capture_replay;
        let mut shown = vec![true, on, on];
        shown.extend(self.apps.shown(s));
        shown.extend([on, on && keep != Keep::Drive, on && keep != Keep::Memory]);
        let group = self.group.clone();
        self.cx.change_tree(move |tree| {
            if let Err(e) = group.show_only(tree, &shown) {
                crate::log::error("capture page", &e);
            }
        });
        Ok(())
    }
}

/// What the replay does now.
fn doing(s: &Settings) -> String {
    let status = recorder_host::status();
    if !s.capture_replay || status.state == State::Failed {
        return tr("Keeps the last moments, so that you can save what just happened.").to_owned();
    }
    let secs = status.made.map_or(seconds(s), |made| made.seconds);
    let kept = length_near(secs);
    let key = s.shortcuts.get(Action::SaveReplay);
    match (status.state, key) {
        (State::Waiting, _) if WHEN[when_of(s)].0 == ONLY_IN_APPS => {
            tr("Waits for one of the apps below.").to_owned()
        }
        (State::Waiting, _) => tr("Waits for a game.").to_owned(),
        (State::Starting, _) => tr("Starting…").to_owned(),
        (State::Paused, _) => {
            tr("Paused until you are back. What it has can still be saved.").to_owned()
        }
        (_, Some(key)) => trf("{} saves the last {}.", &[&key, &kept]),
        (_, None) => trf("The last {} are ready to be saved.", &[&kept]),
    }
}

/// What a replay comes to on this PC.
struct Made {
    memory: bool,
    seconds: u32,
    bytes: u64,
}

impl Made {
    fn says(&self, asked: u32) -> String {
        let room = size(self.bytes);
        match (self.memory, self.seconds < asked) {
            (true, false) => trf("Up to {} of memory.", &[&room]),
            (true, true) => trf(
                "Only the last {} fit in {} of memory.",
                &[&length_near(self.seconds), &room],
            ),
            (false, _) => trf("Up to {} on the drive.", &[&room]),
        }
    }
}

/// A length that is no choice, no longer than it is.
fn length_near(secs: u32) -> String {
    length(if secs < 60 {
        secs / 5 * 5
    } else {
        secs / 60 * 60
    })
}

fn made(s: &Settings, pc: Option<&Pc>, keep: Keep, folder: bool) -> Made {
    let has = pc.map(|p| p.has.clone()).unwrap_or_default();
    let mut video = capture_video::wanted(s, &has);
    // Until the graphics card has answered: a large screen's.
    let mut about = 40_000_000;
    if let Some(pc) = pc {
        video = video.made_by(&pc.has, pc.bright);
        about = pc.about(&video);
    }
    let per = bytes_per_sec(busiest(video.rate, about), capture_sound::tracks(s));
    let (memory, seconds) = place(keep, folder, seconds(s), per, memory(s));
    Made {
        memory,
        seconds,
        bytes: per * u64::from(held(memory, seconds)),
    }
}

/// The group, at the end of `column`.
pub(super) fn build(b: &mut Builder, column: NodeId, spots: &mut Spots) -> Result<Controls> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let s = saved();
    let on = spots.switch(b, "Instant replay", " ")?;
    let on = (on.0.noted(b.tree(), None)?, on.1);
    on.1.on_change(|on| {
        save(|s| s.capture_replay = on);
        APPS.asked_again();
    });

    let names = LENGTHS.map(length);
    let lengths = Select::new(&cx, &layer, b.tree(), tr("Length"), &names, None)?;
    lengths.on_change(|i| save(|s| s.capture_seconds = LENGTHS[i]));
    let lengths = (spots.row(b, "Length", lengths.node())?, lengths);

    let names = WHEN.map(|(_, n, _)| tr(n).to_owned());
    let when = Select::new(&cx, &layer, b.tree(), tr("When it runs"), &names, None)?;
    when.on_change(|i| {
        save(|s| s.capture_when = WHEN[i].0.into());
        super::capture_page::again();
    });
    let when = (spots.row(b, "When it runs", when.node())?, when);

    let apps = APPS.build(b, spots)?;

    let words = KEEPS.map(|(_, name)| tr(name));
    let keep = Segmented::new(&cx, b.tree(), tr("Kept in"), &words, 0)?;
    keep.on_change(|i| save(|s| s.capture_keep = KEEPS[i].0.into()));
    let keep = (spots.row(b, "Kept in", keep.node())?, keep);

    let range = Range {
        min: f64::from(LEAST),
        max: f64::from(most_memory()),
        value: f64::from(memory(&s)),
        step: f64::from(STEP),
    };
    let given = Slider::new(&cx, b.tree(), tr("Memory for it"), range)?
        .default_value(f64::from(memory(&Settings::default())))
        .format(|v| size((v as u64) << 20));
    given.on_settle(|v| save(|s| s.capture_memory_mb = v as u32));
    let given = (spots.row(b, "Memory for it", given.node())?, given);

    let change = Button::new(&cx, b.tree(), tr("Choose…"), Variant::Secondary)?
        .named(&trf("{}, {}", &[&tr("Choose…"), &tr("Folder on a drive")]));
    let ui = Rc::downgrade(&cx.ui);
    change.on_invoke(move || {
        if let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) {
            let now = folder(&saved());
            pick_folder(poster, tr("Folder for the replay"), now, set_folder);
        }
    });
    let folder = spots.row(b, "Folder on a drive", change.node())?;
    let folder = folder.noted(b.tree(), None)?;

    let mut rows = vec![on.0.clone(), lengths.0.clone(), when.0.clone()];
    rows.extend(apps.all());
    rows.extend([keep.0.clone(), given.0.clone(), folder.clone()]);
    let group = SettingGroup::new(&cx, b.tree(), tr("Instant replay"), rows)?;
    b.tree().append(column, group.node());
    b.live(group.clone());
    b.live(lengths.1.clone());
    b.live(when.1.clone());
    apps.live(b);
    b.live(keep.1.clone());
    b.live(given.1.clone());
    b.live(change);
    Ok(Controls {
        cx,
        group,
        on,
        length: lengths,
        when,
        apps,
        keep,
        memory: given,
        folder,
    })
}

/// The replay runs for the app whose program is `path` too.
pub fn add_app(path: &str) {
    APPS.add(path);
}

/// The replay's pieces go to a folder in `path`.
pub fn set_folder(path: &Path) {
    save(|s| s.capture_buffer_folder = path.to_string_lossy().into_owned());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_replay_is_given_a_quarter_of_the_memory_at_the_most() {
        let mut s = Settings::default();
        let memory_is = |memory| {
            let drives = vec!['C'];
            use_fake(Some(Room { memory, drives }));
        };
        memory_is(16 << 30);
        s.capture_memory_mb = 512;
        assert_eq!((most_memory(), memory(&s)), (4096, 512));
        s.capture_memory_mb = 100_000;
        assert_eq!(memory(&s), 4096);
        // A PC with 7.8 GB for programs, as an 8 GB one says.
        memory_is(7_990 << 20);
        assert_eq!(most_memory(), 1920);
        use_fake(None);
        s.capture_seconds = 5;
        assert_eq!(seconds(&s), 15);
        s.capture_seconds = 90_000;
        assert_eq!(seconds(&s), 1800);
    }

    /// The first time it is turned on, all of it is kept: on any screen and
    /// with any preset, where the PC has the memory.
    #[test]
    fn the_length_it_begins_with_fits_in_the_memory_it_begins_with() {
        use vanta_capture::codec::Able;
        use_fake(Some(Room {
            memory: 16 << 30,
            drives: vec!['C', 'D'],
        }));
        for size in [(1920, 1080), (2560, 1440), (3840, 2160)] {
            for preset in ["performance", "balanced", "quality"] {
                let pc = Pc {
                    has: ["h264", "hevc:10"].map(|w| Able::parse(w).unwrap()).into(),
                    size,
                    part: false,
                    refresh: 144,
                    bright: false,
                };
                let mut s = Settings::default();
                s.capture_preset = preset.into();
                let made = made(&s, Some(&pc), keep(&s), false);
                let is = (made.memory, made.seconds);
                assert_eq!(is, (true, s.capture_seconds), "{size:?} {preset}");
            }
        }
        use_fake(None);
    }

    #[test]
    fn no_drive_is_written_to_unasked_where_there_is_a_choice() {
        let mut s = Settings::default();
        let drives_are = |drives: &[char]| {
            use_fake(Some(Room {
                memory: 16 << 30,
                drives: drives.to_vec(),
            }));
        };
        drives_are(&['C', 'D']);
        assert_eq!(folder(&s), None);
        s.capture_buffer_folder = r"D:\Buffer".into();
        let chosen = PathBuf::from(r"D:\Buffer\VANTA replay");
        assert_eq!(folder(&s), Some(chosen));
        s.capture_buffer_folder.clear();
        drives_are(&['C']);
        let own = vanta_core::paths::local_dir().map(|d| d.join("replay"));
        assert_eq!(folder(&s), own);
        use_fake(None);
    }

    #[test]
    fn an_app_is_chosen_wherever_its_program_is() {
        let mut s = Settings::default();
        APPS.keep(&mut s, r"C:\Ride\1\ride.exe", true);
        APPS.keep(&mut s, r"D:\Ride\2\RIDE.exe", true);
        assert_eq!(s.capture_apps, [r"D:\Ride\2\RIDE.exe"]);
        APPS.keep(&mut s, r"D:\ride.exe", false);
        assert!(s.capture_apps.is_empty());
    }
}
