//! The island's choices (`04` S4): the overlay's plate at rest, a panel of
//! pages when it opens. Whether it is on is `Settings::island_enabled`
//! (0.1.0's, kept); it works only while the overlay is on. Its shortcut is
//! `Settings::shortcuts.island`.
//!
//! Also the island's own data, which are not choices: the to-do list (kept
//! in `island-todo.json` beside the settings) and the focus timer's
//! phases.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bar_look::Glass;

/// A page of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Page {
    NowPlaying,
    Volume,
    Mixer,
    Todo,
    Focus,
    Devices,
    Actions,
    System,
}

impl Page {
    /// Every page, in `04`'s order.
    pub const ALL: [Page; 8] = [
        Page::NowPlaying,
        Page::Volume,
        Page::Mixer,
        Page::Todo,
        Page::Focus,
        Page::Devices,
        Page::Actions,
        Page::System,
    ];
}

/// A page and whether the panel shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageChoice {
    pub page: Page,
    pub on: bool,
}

/// What opens the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trigger {
    /// The pointer resting on the plate for [`HOVER_INTENT`].
    #[default]
    Hover,
    Click,
    /// Only the shortcut.
    Shortcut,
}

/// How long the pointer rests on the plate before it opens (`04`).
pub const HOVER_INTENT: Duration = Duration::from_millis(150);

/// The panel's size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Size {
    Small,
    #[default]
    Medium,
    Large,
}

impl Size {
    /// The panel at this size, times its medium one: `02`'s caption, body
    /// and title line heights (16, 20, 24) to the body's.
    pub fn factor(self) -> f32 {
        match self {
            Size::Small => 0.8,
            Size::Medium => 1.0,
            Size::Large => 1.2,
        }
    }
}

/// The corners' radii the island may take: `02`'s radius tokens, `r.xl`
/// (the island's) by default.
pub const RADII: [u8; 5] = [6, 10, 14, 20, 28];

/// The focus timer's phases, minutes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusTimes {
    pub focus: u8,
    pub rest: u8,
}

impl Default for FocusTimes {
    /// `04`'s Pomodoro: 25 and 5.
    fn default() -> Self {
        Self { focus: 25, rest: 5 }
    }
}

/// The longest phase, minutes.
pub const FOCUS_MAX: u8 = 120;

/// What the user chose for the island.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Island {
    /// Every page in the panel's order, and which it shows.
    pub pages: Vec<PageChoice>,
    /// The page it opens on.
    pub first: Page,
    pub trigger: Trigger,
    pub size: Size,
    /// The panel: solid black or one of the glass looks.
    pub material: Glass,
    /// Its corners, DIPs: one of [`RADII`].
    pub radius: u8,
    /// It opens over a game the way it does elsewhere; otherwise there
    /// only the shortcut opens it.
    pub in_games: bool,
    pub focus: FocusTimes,
}

impl Default for Island {
    fn default() -> Self {
        Self {
            pages: Page::ALL
                .iter()
                .map(|&page| PageChoice { page, on: true })
                .collect(),
            first: Page::NowPlaying,
            trigger: Trigger::default(),
            size: Size::default(),
            material: Glass::Solid,
            radius: 28,
            in_games: false,
            focus: FocusTimes::default(),
        }
    }
}

impl Island {
    /// The pages it shows, in order: every page once (a file that lost or
    /// repeated one is mended), and at least one.
    pub fn shown(&self) -> Vec<Page> {
        let pages = self.mended();
        let on: Vec<Page> = pages.iter().filter(|c| c.on).map(|c| c.page).collect();
        if on.is_empty() {
            vec![pages[0].page]
        } else {
            on
        }
    }

    /// Every page once, in the saved order, those missing at the end.
    pub fn mended(&self) -> Vec<PageChoice> {
        let mut out: Vec<PageChoice> = Vec::new();
        for c in &self.pages {
            if !out.iter().any(|o| o.page == c.page) {
                out.push(*c);
            }
        }
        for page in Page::ALL {
            if !out.iter().any(|o| o.page == page) {
                out.push(PageChoice { page, on: false });
            }
        }
        out
    }

    /// The page it opens on: the chosen one if shown, else the first shown.
    pub fn opens_on(&self) -> Page {
        let shown = self.shown();
        if shown.contains(&self.first) {
            self.first
        } else {
            shown[0]
        }
    }

    /// Shows or hides `page` (the last page shown stays).
    pub fn set_on(&mut self, page: Page, on: bool) {
        let mut pages = self.mended();
        if !on && pages.iter().filter(|c| c.on).count() <= 1 {
            return;
        }
        if let Some(c) = pages.iter_mut().find(|c| c.page == page) {
            c.on = on;
        }
        self.pages = pages;
    }

    /// Moves `page` to `to` in the order.
    pub fn move_page(&mut self, page: Page, to: usize) {
        let mut pages = self.mended();
        let Some(from) = pages.iter().position(|c| c.page == page) else {
            return;
        };
        let c = pages.remove(from);
        pages.insert(to.min(pages.len()), c);
        self.pages = pages;
    }

    /// The radius, one of [`RADII`] (the nearest).
    pub fn radius(&self) -> f32 {
        let r = RADII
            .iter()
            .min_by_key(|&&r| r.abs_diff(self.radius))
            .copied()
            .unwrap_or(28);
        f32::from(r)
    }
}

/// A row of the to-do list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Todo {
    pub text: String,
    pub done: bool,
}

/// The to-do list (`04` S4: added with Enter, checked, the done ones
/// cleared), newest first as the reference's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Todos {
    pub rows: Vec<Todo>,
    /// There is a file, and what is in it could be neither read nor kept.
    #[serde(skip)]
    unread: bool,
}

impl From<Vec<Todo>> for Todos {
    fn from(rows: Vec<Todo>) -> Self {
        Self {
            rows,
            unread: false,
        }
    }
}

/// The longest row kept, characters.
pub const TODO_MAX_CHARS: usize = 200;

impl Todos {
    /// Adds `text` at the top (nothing for blank text).
    pub fn add(&mut self, text: &str) -> bool {
        let text: String = text.trim().chars().take(TODO_MAX_CHARS).collect();
        if text.is_empty() {
            return false;
        }
        self.rows.insert(0, Todo { text, done: false });
        true
    }

    pub fn toggle(&mut self, index: usize) {
        if let Some(t) = self.rows.get_mut(index) {
            t.done = !t.done;
        }
    }

    pub fn clear_done(&mut self) {
        self.rows.retain(|t| !t.done);
    }

    pub fn path(dir: &Path) -> PathBuf {
        dir.join("island-todo.json")
    }

    /// The list in `dir`, empty when there is none. One that is there and
    /// cannot be read is not written over; one that is no list any more is
    /// kept beside the new one.
    pub fn load(dir: &Path) -> Self {
        let path = Self::path(dir);
        let kept = match std::fs::read(&path) {
            Ok(raw) => {
                let text = String::from_utf8_lossy(&raw);
                match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
                    Ok(list) => return list,
                    Err(_) => std::fs::copy(&path, path.with_extension("json.corrupt")).is_ok(),
                }
            }
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        };
        Self {
            unread: !kept,
            ..Self::default()
        }
    }

    /// Writes the list whole (a file beside it, then renamed over it).
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        if self.unread {
            return Err(std::io::Error::other("the list there cannot be read"));
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::settings::write_whole(Self::path(dir), text)
    }
}

/// A phase of the focus timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Focus,
    Rest,
}

/// The focus timer (`04` S4): focus, then rest, then focus again, each
/// as long as [`FocusTimes`] says; started, paused, skipped. Times are
/// given to it, so it is the same on any clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Timer {
    pub times: FocusTimes,
    pub phase: Phase,
    /// The focus phases begun, this one included.
    pub round: u32,
    /// How much of the phase is left, as of `since` (or now, while paused).
    left: Duration,
    /// When it last started running; `None` while paused.
    since: Option<Duration>,
}

impl Timer {
    /// A timer at the start of its first focus phase, paused.
    pub fn new(times: FocusTimes) -> Self {
        Self {
            times,
            phase: Phase::Focus,
            round: 1,
            left: Self::length(times, Phase::Focus),
            since: None,
        }
    }

    /// Its phases' lengths are `times` from `now` on. What is gone of the
    /// phase it is in stays gone: a longer one has more left, a shorter one
    /// less, and one that is over by its new length ends now.
    pub fn retime(&mut self, times: FocusTimes, now: Duration) {
        if times == self.times {
            return;
        }
        let gone = Self::length(self.times, self.phase).saturating_sub(self.left(now));
        self.times = times;
        self.left = Self::length(times, self.phase).saturating_sub(gone);
        self.since = self.since.map(|_| now);
    }

    fn length(times: FocusTimes, phase: Phase) -> Duration {
        let minutes = match phase {
            Phase::Focus => times.focus,
            Phase::Rest => times.rest,
        };
        Duration::from_secs(u64::from(minutes.clamp(1, FOCUS_MAX)) * 60)
    }

    pub fn running(&self) -> bool {
        self.since.is_some()
    }

    /// What is left of the phase at `now`.
    pub fn left(&self, now: Duration) -> Duration {
        match self.since {
            Some(since) => self.left.saturating_sub(now.saturating_sub(since)),
            None => self.left,
        }
    }

    /// How far through the phase it is at `now`, 0 to 1 (the ring).
    pub fn progress(&self, now: Duration) -> f32 {
        let all = Self::length(self.times, self.phase).as_secs_f32();
        (1.0 - self.left(now).as_secs_f32() / all).clamp(0.0, 1.0)
    }

    pub fn start(&mut self, now: Duration) {
        if self.since.is_none() {
            self.since = Some(now);
        }
    }

    pub fn pause(&mut self, now: Duration) {
        self.left = self.left(now);
        self.since = None;
    }

    /// The next phase, from its start, running if this one was.
    pub fn skip(&mut self, now: Duration) {
        let running = self.running();
        self.phase = match self.phase {
            Phase::Focus => Phase::Rest,
            Phase::Rest => {
                self.round += 1;
                Phase::Focus
            }
        };
        self.left = Self::length(self.times, self.phase);
        self.since = running.then_some(now);
    }

    /// Back to the start of the first focus phase, paused.
    pub fn stop(&mut self) {
        *self = Self::new(self.times);
    }

    /// When the phase ends, if it runs.
    pub fn ends_at(&self) -> Option<Duration> {
        self.since.map(|since| since + self.left)
    }

    /// At `now`: whether the phase ended, and if so the next one begun
    /// (running on, as a Pomodoro does).
    pub fn tick(&mut self, now: Duration) -> bool {
        match self.ends_at() {
            Some(end) if now >= end => {
                self.skip(end);
                // The PC slept through this one too, and maybe a night of
                // them: it begins now.
                if self.ends_at().is_some_and(|end| now >= end) {
                    self.since = Some(now);
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_shown_once_in_the_saved_order() {
        let mut i = Island::default();
        assert_eq!(i.shown(), Page::ALL.to_vec());
        i.move_page(Page::Focus, 0);
        assert_eq!(i.shown()[0], Page::Focus);
        assert_eq!(i.shown().len(), 8);
        i.set_on(Page::Mixer, false);
        assert!(!i.shown().contains(&Page::Mixer));
        // A file that lost a page and repeated another is mended.
        i.pages = vec![
            PageChoice {
                page: Page::Todo,
                on: true,
            },
            PageChoice {
                page: Page::Todo,
                on: false,
            },
        ];
        assert_eq!(i.mended().len(), 8);
        assert_eq!(i.shown(), vec![Page::Todo]);
    }

    #[test]
    fn the_last_page_shown_stays_and_it_opens_on_a_shown_one() {
        let mut i = Island::default();
        for page in Page::ALL {
            i.set_on(page, false);
        }
        assert_eq!(i.shown().len(), 1);
        i.first = Page::Devices;
        assert_eq!(i.opens_on(), i.shown()[0]);
        i.set_on(Page::Devices, true);
        assert_eq!(i.opens_on(), Page::Devices);
    }

    #[test]
    fn its_corners_are_one_of_02_s_radii() {
        let mut i = Island::default();
        assert_eq!(i.radius(), 28.0);
        i.radius = 13;
        assert_eq!(i.radius(), 14.0);
        i.radius = 0;
        assert_eq!(i.radius(), 6.0);
    }

    #[test]
    fn a_file_without_the_section_gets_the_defaults() {
        let i: Island = serde_json::from_str("{}").unwrap();
        assert_eq!(i, Island::default());
        let i: Island = serde_json::from_str(r#"{"trigger":"click","size":"large"}"#).unwrap();
        assert_eq!((i.trigger, i.size.factor()), (Trigger::Click, 1.2));
    }

    #[test]
    fn new_lengths_keep_what_a_timer_has_done() {
        let minutes = |n: u64| Duration::from_secs(n * 60);
        let times = |focus, rest| FocusTimes { focus, rest };
        // Not begun: simply the new length.
        let mut t = Timer::new(times(25, 5));
        t.retime(times(50, 10), minutes(1));
        assert_eq!(t.left(minutes(1)), minutes(50));
        // Running for ten minutes: they stay done, and it runs on.
        t.start(minutes(1));
        t.retime(times(30, 10), minutes(11));
        assert!(t.running());
        assert_eq!(t.left(minutes(11)), minutes(20));
        assert_eq!(t.left(minutes(15)), minutes(16));
        assert_eq!(t.ends_at(), Some(minutes(31)));
        // Paused, then changed: the round and the rest of it are kept.
        t.pause(minutes(15));
        t.retime(times(40, 10), minutes(20));
        assert!(!t.running());
        assert_eq!((t.round, t.left(minutes(20))), (1, minutes(26)));
        // Shorter than what is done: over.
        t.start(minutes(20));
        t.retime(times(5, 10), minutes(21));
        assert!(t.tick(minutes(21)));
        assert_eq!(t.phase, Phase::Rest);
        assert_eq!(t.left(minutes(21)), minutes(10), "the new break too");
    }

    #[test]
    fn to_dos_are_kept_in_their_file() {
        let dir = std::env::temp_dir().join(format!("vanta-todo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Todos::load(&dir), Todos::default());
        let mut t = Todos::default();
        t.add("Call");
        t.save(&dir).unwrap();
        assert_eq!(Todos::load(&dir), t);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_list_that_cannot_be_read_is_not_lost() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let list = Todos::from(vec![Todo {
            text: "Call".into(),
            done: false,
        }]);
        list.save(dir).unwrap();
        // Held by another program: nothing is saved over it.
        let mut how = std::fs::OpenOptions::new();
        let held = how.read(true).share_mode(0).open(Todos::path(dir)).unwrap();
        let mut empty = Todos::load(dir);
        drop(held);
        assert!(empty.rows.is_empty());
        empty.add("Milk");
        assert!(empty.save(dir).is_err());
        assert_eq!(Todos::load(dir), list);
        // Damaged: kept beside the new one.
        std::fs::write(Todos::path(dir), "{\"rows\": [").unwrap();
        let mut new = Todos::load(dir);
        new.add("Bread");
        new.save(dir).unwrap();
        assert_eq!(Todos::load(dir), new);
        let kept = Todos::path(dir).with_extension("json.corrupt");
        assert_eq!(std::fs::read_to_string(kept).unwrap(), "{\"rows\": [");
    }

    fn s(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    #[test]
    fn the_timer_runs_pauses_and_goes_from_focus_to_rest() {
        let mut t = Timer::new(FocusTimes::default());
        assert_eq!(t.left(s(100)), s(25 * 60));
        t.start(s(10));
        assert_eq!(t.left(s(70)), s(24 * 60));
        assert!((t.progress(s(10 + 750)) - 0.5).abs() < 1e-6);
        t.pause(s(70));
        assert_eq!(t.left(s(5000)), s(24 * 60));
        t.start(s(100));
        assert!(!t.tick(s(100 + 24 * 60 - 1)));
        assert!(t.tick(s(100 + 24 * 60)));
        assert_eq!((t.phase, t.round), (Phase::Rest, 1));
        assert!(t.running());
        assert_eq!(t.left(s(100 + 24 * 60 + 60)), s(4 * 60));
        assert!(t.tick(s(100 + 29 * 60)));
        assert_eq!((t.phase, t.round), (Phase::Focus, 2));
    }

    /// The PC slept through the night with the timer on: one phase ended,
    /// and the next begins as it wakes instead of twenty ending at once.
    #[test]
    fn a_night_asleep_ends_one_phase() {
        let mut t = Timer::new(FocusTimes::default());
        t.start(s(0));
        let morning = 8 * 3600;
        assert!(t.tick(s(morning)));
        assert_eq!((t.phase, t.round), (Phase::Rest, 1));
        assert_eq!(t.left(s(morning)), s(5 * 60));
        assert!(!t.tick(s(morning + 1)));
    }

    #[test]
    fn skipping_and_stopping() {
        let mut t = Timer::new(FocusTimes {
            focus: 50,
            rest: 10,
        });
        t.skip(s(0));
        assert_eq!(
            (t.phase, t.left(s(0)), t.running()),
            (Phase::Rest, s(600), false)
        );
        t.start(s(0));
        t.skip(s(30));
        assert_eq!((t.phase, t.round, t.running()), (Phase::Focus, 2, true));
        assert_eq!(t.ends_at(), Some(s(30 + 3000)));
        t.stop();
        assert_eq!(
            t,
            Timer::new(FocusTimes {
                focus: 50,
                rest: 10
            })
        );
    }

    #[test]
    fn to_dos_are_added_on_top_checked_and_cleared() {
        let mut t = Todos::default();
        assert!(!t.add("   "));
        assert!(t.add(" Milk "));
        assert!(t.add("Bread"));
        assert_eq!(t.rows[0].text, "Bread");
        t.toggle(1);
        assert_eq!(
            t.rows.iter().map(|r| r.done).collect::<Vec<_>>(),
            [false, true]
        );
        t.clear_done();
        assert_eq!(
            t.rows,
            vec![Todo {
                text: "Bread".into(),
                done: false
            }]
        );
        assert!(t.add(&"x".repeat(500)));
        assert_eq!(t.rows[0].text.chars().count(), TODO_MAX_CHARS);
    }
}
