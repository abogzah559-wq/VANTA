//! What the gallery and the capture panel show (`05` C8): the clips,
//! recordings and screenshots VANTA saved that are still there, the newest
//! first, by day and by game.
//!
//! Only what is on VANTA's own list ([`vanta_capture::shelf`]): other
//! videos in the same folder are not its to show, or to delete.

use std::cell::RefCell;
use std::path::Path;

use chrono::{DateTime, Datelike, Local, NaiveDate, Timelike};
use vanta_capture::names::{self, What};
use vanta_capture::shelf::Shot;
use vanta_capture::shot::LIGHT;
use vanta_health::battery::Day;

use super::alerts::time_name;
use super::health_battery::day_month;
use super::weather_pop::isolated;
use crate::i18n::tr;

/// What is shown: the kinds switched on (none: all of them), and of those
/// the favourites alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Filter {
    /// Clips, recordings, screenshots.
    pub kinds: [bool; 3],
    pub favourites: bool,
}

/// The kinds, in the order of the filter's chips.
pub const KINDS: [What; 3] = [What::Clip, What::Recording, What::Screenshot];

impl Filter {
    fn has(self, s: &Shot) -> bool {
        let kind = KINDS.iter().position(|k| *k == s.what);
        let all = self.kinds == [false; 3];
        (all || kind.is_some_and(|k| self.kinds[k])) && (s.favourite || !self.favourites)
    }

    /// The chips that are on: the three kinds and the favourites.
    pub fn chips(self) -> [bool; 4] {
        let [a, b, c] = self.kinds;
        [a, b, c, self.favourites]
    }

    pub fn of_chips(on: &[bool]) -> Self {
        let on = |i| on.get(i).copied().unwrap_or_default();
        Self {
            kinds: [on(0), on(1), on(2)],
            favourites: on(3),
        }
    }
}

/// What was captured of one game on one day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub day: NaiveDate,
    pub game: String,
    pub shots: Vec<Shot>,
}

/// The game or the app it is of, as its name has it.
pub fn game(path: &Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy());
    match name.as_deref().and_then(names::program_in) {
        // What a capture of the whole screen is named.
        Some("Desktop") => tr("Desktop").to_owned(),
        Some(program) => program.to_owned(),
        // It was named anew.
        None => {
            let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned());
            stem.unwrap_or_default()
        }
    }
}

fn local(made: u64) -> DateTime<Local> {
    let at = i64::try_from(made).unwrap_or_default();
    let at = DateTime::from_timestamp(at, 0).unwrap_or_default();
    at.with_timezone(&Local)
}

/// The first `most` that `filter` shows, the newest day first, on a day the
/// game captured last first; and how many more there are.
pub fn groups(shots: &[Shot], filter: Filter, most: usize) -> (Vec<Group>, usize) {
    let mut groups: Vec<Group> = Vec::new();
    let mut n = 0;
    let mut newest: Vec<&Shot> = shots.iter().filter(|s| filter.has(s)).collect();
    newest.sort_by_key(|s| std::cmp::Reverse(s.made));
    for &shot in newest.iter().take(most) {
        let (day, game) = (local(shot.made).date_naive(), game(&shot.path));
        n += 1;
        match groups.iter_mut().find(|g| g.day == day && g.game == game) {
            Some(group) => group.shots.push(shot.clone()),
            None => groups.push(Group {
                day,
                game,
                shots: vec![shot.clone()],
            }),
        }
    }
    (groups, newest.len() - n)
}

/// Those that are still there. An HDR screenshot's light is not one of its
/// own beside its picture.
pub fn there(shots: &[Shot]) -> Vec<Shot> {
    let light = |s: &Shot| {
        let ext = s.path.extension().and_then(|e| e.to_str());
        let stem = s.path.with_extension("");
        let picture = |o: &Shot| o.path != s.path && o.path.with_extension("") == stem;
        ext == Some(LIGHT) && shots.iter().any(picture)
    };
    let shown = shots.iter().filter(|s| !light(s));
    shown.filter(|s| s.path.is_file()).cloned().collect()
}

/// A day as a heading says it.
pub fn day_words(day: NaiveDate, today: NaiveDate) -> String {
    if day == today {
        return tr("Today").to_owned();
    }
    if today.pred_opt() == Some(day) {
        return tr("Yesterday").to_owned();
    }
    let of = Day {
        year: u16::try_from(day.year()).unwrap_or_default(),
        month: u8::try_from(day.month()).unwrap_or(1),
        day: u8::try_from(day.day()).unwrap_or(1),
    };
    day_month(of, today.year())
}

/// When it was saved, on its day.
pub fn time_words(made: u64) -> String {
    let t = local(made);
    time_name(t.hour(), t.minute())
}

/// The day it was saved, as a heading says it.
pub fn day_of(shot: &Shot) -> String {
    day_words(local(shot.made).date_naive(), Local::now().date_naive())
}

/// How long a video is: "0:45", "12:03", "1:02:03".
pub fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// [`clock`] among other words, Arabic ones too.
pub fn length_words(seconds: u64) -> String {
    isolated(&clock(seconds))
}

thread_local! {
    static FAKE: RefCell<Option<Vec<Shot>>> = const { RefCell::new(None) };
}

/// Tests: these are what was saved, whether they are there or not.
pub fn use_fake(shots: Option<Vec<Shot>>) {
    FAKE.with(|f| *f.borrow_mut() = shots);
}

/// Has `done` told what there is: read on a thread, as a drive that sleeps
/// takes its time.
pub fn read(ui: &vanta_ui::Ui, done: impl FnOnce(Vec<Shot>) + Send + 'static) {
    if let Some(fake) = FAKE.with(|f| f.borrow().clone()) {
        return done(fake);
    }
    let Ok(poster) = ui.poster() else {
        return;
    };
    let reads = move || {
        let shots = there(&super::capture_files::listed());
        poster.post(move || done(shots));
    };
    let started = std::thread::Builder::new()
        .name("gallery".into())
        .spawn(reads);
    if let Err(e) = started {
        crate::log::error("gallery", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(day: u32, hour: u32) -> u64 {
        let t = Local.with_ymd_and_hms(2026, 12, day, hour, 0, 0).unwrap();
        t.timestamp() as u64
    }

    fn shot(name: &str, what: What, made: u64) -> Shot {
        Shot {
            path: Path::new(r"D:\Videos").join(name),
            what,
            made,
            size: 1,
            favourite: name.contains("Ride"),
        }
    }

    fn some() -> Vec<Shot> {
        vec![
            shot("Ride 2026-12-22 20-00-00 Clip.mp4", What::Clip, at(22, 20)),
            shot("Ride 2026-12-23 19-00-00 Clip.mp4", What::Clip, at(23, 19)),
            shot("Mine 2026-12-23 20-00-00.mp4", What::Recording, at(23, 20)),
            shot("Ride 2026-12-23 21-00-00.png", What::Screenshot, at(23, 21)),
            shot("my best one.mp4", What::Clip, at(23, 22)),
        ]
    }

    #[test]
    fn the_newest_day_is_first_and_its_game_captured_last() {
        let (groups, more) = groups(&some(), Filter::default(), 48);
        let of: Vec<(u32, &str, usize)> = groups
            .iter()
            .map(|g| (g.day.day(), g.game.as_str(), g.shots.len()))
            .collect();
        let days = [
            (23, "my best one", 1),
            (23, "Ride", 2),
            (23, "Mine", 1),
            (22, "Ride", 1),
        ];
        assert_eq!((of.as_slice(), more), (&days[..], 0));
        assert_eq!(groups[1].shots[0].what, What::Screenshot);
    }

    #[test]
    fn the_filter_shows_the_kinds_chosen_and_among_them_the_favourites() {
        let count = |chips: [bool; 4]| {
            let filter = Filter::of_chips(&chips);
            assert_eq!(filter.chips(), chips);
            let (groups, _) = groups(&some(), filter, 48);
            groups.iter().map(|g| g.shots.len()).sum::<usize>()
        };
        assert_eq!(count([false; 4]), 5);
        assert_eq!(count([true, false, false, false]), 3);
        assert_eq!(count([true, true, false, false]), 4);
        assert_eq!(count([false, false, false, true]), 3);
        assert_eq!(count([true, false, false, true]), 2);
        let (first, more) = groups(&some(), Filter::default(), 2);
        assert_eq!((first.len(), more), (2, 3));
    }

    #[test]
    fn what_is_gone_is_not_shown_nor_the_light_beside_a_picture() {
        let dir = std::env::temp_dir().join(format!("gallery-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let named = |name: &str| Shot {
            path: dir.join(name),
            ..shot(name, What::Screenshot, 1)
        };
        let (picture, light) = (named("a.png"), named(&format!("a.{LIGHT}")));
        let (alone, gone) = (named(&format!("b.{LIGHT}")), named("c.png"));
        for s in [&picture, &light, &alone] {
            std::fs::write(&s.path, "x").unwrap();
        }
        let all = [picture.clone(), light, alone.clone(), gone];
        assert_eq!(there(&all), [picture, alone]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn days_and_lengths_read_as_they_are_said() {
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        assert_eq!(day_words(day(24), day(24)), tr("Today"));
        assert_eq!(day_words(day(23), day(24)), tr("Yesterday"));
        assert!(day_words(day(2), day(24)).starts_with("2 "));
        assert!(length_words(45).contains("0:45"));
        assert!(length_words(3723).contains("1:02:03"));
    }
}
