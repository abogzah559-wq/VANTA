//! The island's choices (`04` S4): the overlay's plate at rest, a panel of
//! pages when it opens. Whether it is on is `Settings::island_enabled`
//! (0.1.0's, kept); it works only while the overlay is on. Its shortcut is
//! `Settings::shortcuts.island`.
//!
//! Also the focus timer, which the widgets panel shows, and its phases.

use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};

use crate::bar_look::Glass;

/// A page of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Page {
    NowPlaying,
}

impl Page {
    /// Every page, in the order they come in.
    pub const ALL: [Page; 1] = [Page::NowPlaying];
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
    #[serde(deserialize_with = "known_pages")]
    pub pages: Vec<PageChoice>,
    /// The page it opens on.
    #[serde(deserialize_with = "known_page")]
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

/// The choices of the pages there are; up to 0.2.4 there were more.
fn known_pages<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PageChoice>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(d)?;
    let known = all.into_iter().map(serde_json::from_value);
    Ok(known.filter_map(Result::ok).collect())
}

/// A page there is; the first one for one that went.
fn known_page<'de, D: Deserializer<'de>>(d: D) -> Result<Page, D::Error> {
    let name = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(name).unwrap_or(Page::NowPlaying))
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
    fn every_page_is_shown_once_and_the_last_one_stays() {
        let mut i = Island::default();
        assert_eq!(i.shown(), Page::ALL);
        for page in Page::ALL {
            i.set_on(page, false);
        }
        assert_eq!(i.shown().len(), 1);
        assert_eq!(i.opens_on(), i.shown()[0]);
        // A file that repeated a page, or lost them all, is mended.
        let c = PageChoice {
            page: Page::NowPlaying,
            on: true,
        };
        for pages in [vec![c, c], Vec::new()] {
            i.pages = pages;
            assert_eq!(i.mended().len(), Page::ALL.len());
            assert_eq!(i.shown(), [Page::NowPlaying]);
        }
    }

    /// The pages up to 0.2.4 had are left out of a file that still names
    /// them, and nothing else of it is lost.
    #[test]
    fn a_file_with_the_pages_that_went_is_read() {
        let text = r#"{"pages":[{"page":"todo","on":true},{"page":"now-playing","on":true},
            {"page":"mixer","on":false},{"page":"system","on":true}],"first":"focus",
            "trigger":"click","radius":14,"in_games":true,"focus":{"focus":50,"rest":10}}"#;
        let i: Island = serde_json::from_str(text).unwrap();
        assert_eq!(i.shown(), [Page::NowPlaying]);
        assert_eq!(i.opens_on(), Page::NowPlaying);
        assert_eq!(
            (i.trigger, i.radius, i.in_games),
            (Trigger::Click, 14, true)
        );
        assert_eq!((i.focus.focus, i.focus.rest), (50, 10));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("vanta-settings.json");
        std::fs::write(&file, format!(r#"{{"language":"ar","island":{text}}}"#)).unwrap();
        let s = crate::settings::load_settings(dir.path());
        assert_eq!((s.language.as_str(), s.island), ("ar", i));
        assert!(!file.with_extension("json.corrupt").exists());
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
}
