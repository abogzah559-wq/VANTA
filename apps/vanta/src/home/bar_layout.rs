//! Where the bar's elements go (`04` S1.7, `_dev/decisions.md`): three
//! zones, leading, centre and trailing, filled by a preset or by the user,
//! and the room between neighbours.
//!
//! - `Windows`: as Windows 11's taskbar (S1.6). Widgets leads, Start to the
//!   apps are in the centre, the notification area trails; with Windows'
//!   apps aligned to the start, Start to the apps lead and Widgets goes
//!   before the notification area. The weather (`04` S3) follows Widgets:
//!   Windows 11 draws its weather in the Widgets button.
//! - `Centred`: those three zones one after the other, in the centre, in one
//!   island as wide as they are: each element keeps its side of the apps.
//! - `Split`: `Windows`' zones with the apps centred, each an island.
//!   Beside an island there is no bar: the pointer reaches what is there.
//! - `Custom`: what the user dragged where (the edit mode), kept by name.
//!
//! The bar is full width (flush with the screen's edge, square, as S1.6's)
//! or floats: inset [`INSET`] from the screen's edge and sides, its corners
//! `r.xl` but never more than half its depth. At the top or at the bottom.
//! An island at the screen's edge stands on it: round where it leaves it.

use std::collections::HashSet;

use vanta_core::settings::{BarZones, Settings};
use vanta_ui::layout::Direction;
use vanta_ui::tokens::{radius, space};

// Windows 11's taskbar, DIPs (`_dev/research/S1.6-system-area.md`).

/// Widgets' distance from the screen's edge, when it leads from there.
pub const EDGE: f32 = 10.0;
/// Between an app-wide button and one of the notification area: Windows'
/// between Widgets and the notification area.
pub const AREA_GAP: f32 = space::SCALE[3];
/// Between the input indicator and the network, volume and battery.
pub const STATUS_GAP: f32 = space::SCALE[1];
/// Between those and the clock (`04` S2), or the bell when the clock is
/// elsewhere.
pub const BELL_GAP: f32 = space::SCALE[2];
/// Before the show-desktop sliver.
pub const DESKTOP_GAP: f32 = space::SCALE[1];
/// A floating bar's distance from the screen's edge and sides (`04` S1.7).
pub const INSET: f32 = space::SCALE[2];

/// Something a layout places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Element {
    Start,
    Search,
    TaskView,
    Widgets,
    /// VANTA's weather (`04` S3).
    Weather,
    /// The apps' buttons.
    Apps,
    /// The notification area's icons: the hidden icons' arrow and the
    /// icons Windows promotes to the taskbar.
    Tray,
    /// The input indicator.
    Language,
    /// The network, volume and battery.
    Status,
    /// VANTA's clock (`04` S2).
    Clock,
    Bell,
    /// The show-desktop sliver.
    Desktop,
}

impl Element {
    pub const ALL: [Self; 12] = [
        Self::Start,
        Self::Search,
        Self::TaskView,
        Self::Widgets,
        Self::Weather,
        Self::Apps,
        Self::Tray,
        Self::Language,
        Self::Status,
        Self::Clock,
        Self::Bell,
        Self::Desktop,
    ];

    /// Its name in the settings.
    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Search => "search",
            Self::TaskView => "taskView",
            Self::Widgets => "widgets",
            Self::Weather => "weather",
            Self::Apps => "apps",
            Self::Tray => "tray",
            Self::Language => "language",
            Self::Status => "status",
            Self::Clock => "clock",
            Self::Bell => "bell",
            Self::Desktop => "desktop",
        }
    }

    /// The element named `name` in the settings.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.name() == name)
    }

    /// As wide as an app, as Windows' buttons beside the apps are.
    pub fn app_wide(self) -> bool {
        matches!(
            self,
            Self::Start | Self::Search | Self::TaskView | Self::Widgets | Self::Apps
        )
    }
}

/// A layout preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preset {
    #[default]
    Windows,
    Centred,
    Split,
    Custom,
}

impl Preset {
    pub const ALL: [Self; 4] = [Self::Windows, Self::Centred, Self::Split, Self::Custom];

    /// Its name in the settings.
    pub fn name(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Centred => "centred",
            Self::Split => "split",
            Self::Custom => "custom",
        }
    }

    /// The preset named `name`; `Windows` for any other name.
    pub fn named(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|p| p.name() == name)
            .unwrap_or_default()
    }
}

/// One of the bar's three zones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zone {
    Leading,
    Centre,
    Trailing,
}

impl Zone {
    pub const ALL: [Self; 3] = [Self::Leading, Self::Centre, Self::Trailing];

    fn index(self) -> usize {
        match self {
            Self::Leading => 0,
            Self::Centre => 1,
            Self::Trailing => 2,
        }
    }
}

/// What each zone holds, in order from the leading edge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Zones([Vec<Element>; 3]);

impl Zones {
    pub fn new(leading: Vec<Element>, centre: Vec<Element>, trailing: Vec<Element>) -> Self {
        Self([leading, centre, trailing])
    }

    /// As Windows 11's taskbar: its apps aligned to the start
    /// (`start_aligned`) or centred.
    pub fn windows(start_aligned: bool) -> Self {
        use Element::*;
        let lead = vec![Start, Search, TaskView, Apps];
        let area = vec![Tray, Language, Status, Clock, Bell, Desktop];
        if start_aligned {
            Self::new(lead, Vec::new(), [vec![Widgets, Weather], area].concat())
        } else {
            Self::new(vec![Widgets, Weather], lead, area)
        }
    }

    /// What `preset` puts where, Windows' apps aligned to the start
    /// (`start_aligned`) or not; `saved` is the custom layout.
    pub fn of(preset: Preset, start_aligned: bool, saved: &BarZones) -> Self {
        match preset {
            Preset::Windows => Self::windows(start_aligned),
            Preset::Centred => {
                // The show-desktop sliver is at the screen's end, where
                // the pointer meets it: in the middle it has no place.
                let mut all = Self::windows(start_aligned).0.concat();
                all.retain(|e| *e != Element::Desktop);
                Self::new(Vec::new(), all, Vec::new())
            }
            Preset::Split => Self::windows(false),
            Preset::Custom => Self::saved(saved, start_aligned),
        }
    }

    /// The custom layout `saved`: each element where it was saved first;
    /// one it does not name goes where `Windows` puts it, after the element
    /// Windows has before it when that one is in the same zone, else first.
    fn saved(saved: &BarZones, start_aligned: bool) -> Self {
        let mut zones = Self::default();
        let mut placed = HashSet::new();
        for (zone, names) in [&saved.leading, &saved.centre, &saved.trailing]
            .into_iter()
            .enumerate()
        {
            for e in names.iter().filter_map(|n| Element::named(n)) {
                if placed.insert(e) {
                    zones.0[zone].push(e);
                }
            }
        }
        let windows = Self::windows(start_aligned);
        for (zone, order) in windows.0.iter().enumerate() {
            for (i, &e) in order.iter().enumerate() {
                if placed.contains(&e) {
                    continue;
                }
                let after = order[..i]
                    .iter()
                    .rev()
                    .find_map(|b| zones.0[zone].iter().position(|x| x == b));
                let at = after.map_or(0, |p| p + 1);
                zones.0[zone].insert(at, e);
                placed.insert(e);
            }
        }
        zones
    }

    /// As the settings keep it.
    pub fn to_saved(&self) -> BarZones {
        let names = |z: &Vec<Element>| z.iter().map(|e| e.name().to_owned()).collect();
        BarZones {
            leading: names(&self.0[0]),
            centre: names(&self.0[1]),
            trailing: names(&self.0[2]),
        }
    }

    /// What `zone` holds, in order.
    pub fn zone(&self, zone: Zone) -> &[Element] {
        &self.0[zone.index()]
    }

    /// The same with the clock where `at` says (`04` S2): left out, at
    /// the bar's leading or trailing end, or where it is; there, when it
    /// is the bar's first or last element (nothing but empty zones between
    /// it and the bar's end), it goes to that end, against the screen's
    /// edge.
    pub fn with_clock(&self, at: ClockAt) -> Self {
        let mut zones = self.clone();
        let found = zones.find(Element::Clock);
        for z in &mut zones.0 {
            z.retain(|&x| x != Element::Clock);
        }
        let end = match at {
            ClockAt::Off => return zones,
            ClockAt::Leading => Zone::Leading,
            ClockAt::Trailing => Zone::Trailing,
            ClockAt::Layout => {
                let Some((zone, index)) = found else {
                    return self.clone();
                };
                let before = &self.0[..zone.index()];
                let after = &self.0[zone.index() + 1..];
                let own = &self.0[zone.index()];
                if index == 0 && before.iter().all(Vec::is_empty) {
                    Zone::Leading
                } else if index + 1 == own.len() && after.iter().all(Vec::is_empty) {
                    Zone::Trailing
                } else {
                    return self.clone();
                }
            }
        };
        match end {
            Zone::Leading => zones.0[0].insert(0, Element::Clock),
            _ => zones.0[2].push(Element::Clock),
        }
        zones
    }

    /// The same without the weather when it is off (`on`).
    pub fn with_weather(&self, on: bool) -> Self {
        let mut zones = self.clone();
        if !on {
            for z in &mut zones.0 {
                z.retain(|&x| x != Element::Weather);
            }
        }
        zones
    }

    /// Where `e` is: its zone and its place there.
    pub fn find(&self, e: Element) -> Option<(Zone, usize)> {
        Zone::ALL
            .into_iter()
            .find_map(|z| self.zone(z).iter().position(|&x| x == e).map(|i| (z, i)))
    }

    /// `e` taken from where it is and put in `zone` at `index` of what is
    /// there without it.
    pub fn moved(&self, e: Element, zone: Zone, index: usize) -> Self {
        let mut zones = self.clone();
        for z in &mut zones.0 {
            z.retain(|&x| x != e);
        }
        let to = &mut zones.0[zone.index()];
        to.insert(index.min(to.len()), e);
        zones
    }

    /// [`Zones::moved`] where the bar shows only `shown` of these: `index`
    /// counts what `shown` has in `zone`, and what does not show now keeps
    /// its place among its neighbours.
    pub fn moved_among(&self, shown: &Self, e: Element, zone: Zone, index: usize) -> Self {
        let there: Vec<Element> = shown
            .zone(zone)
            .iter()
            .copied()
            .filter(|&x| x != e)
            .collect();
        let (before, after) = there.split_at(index.min(there.len()));
        let own: Vec<Element> = self
            .zone(zone)
            .iter()
            .copied()
            .filter(|&x| x != e)
            .collect();
        let place = |x: &Element| own.iter().position(|y| y == x);
        let at = after
            .iter()
            .find_map(place)
            .or_else(|| before.iter().rev().find_map(place).map(|i| i + 1))
            .unwrap_or(own.len());
        self.moved(e, zone, at)
    }
}

/// The room between neighbours `a` and `b`, in that order: Windows' where
/// it has them side by side, none between app-wide buttons, Windows' gap
/// between Widgets and the notification area between an app-wide button
/// and one of the notification area.
pub fn gap(a: Element, b: Element) -> f32 {
    use Element::*;
    if a.app_wide() != b.app_wide() {
        return AREA_GAP;
    }
    match (a, b) {
        (Language, Status) => STATUS_GAP,
        (Status, Bell | Clock) => BELL_GAP,
        // Windows' clock to what follows it.
        (Clock, Bell) => STATUS_GAP,
        (_, Desktop) => DESKTOP_GAP,
        _ => 0.0,
    }
}

/// A part of a zone as the bar makes it: the apps, or a run of the other
/// elements between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Apps,
    Run(Run),
}

/// Elements side by side, not the apps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub elements: Vec<Element>,
    /// The apps are just before it, or just after it.
    pub apps_before: bool,
    pub apps_after: bool,
    /// It starts at the screen's edge.
    pub at_edge: bool,
    /// It ends there.
    pub ends_at_edge: bool,
}

/// `zone`'s elements in parts; the zone starts at the screen's edge
/// (`at_edge`), or ends there.
pub fn parts(zone: &[Element], (at_edge, ends_at_edge): (bool, bool)) -> Vec<Part> {
    let mut out = Vec::new();
    let mut run = Run {
        at_edge,
        ..Run::default()
    };
    for &e in zone {
        if e == Element::Apps {
            if !run.elements.is_empty() {
                run.apps_after = true;
                out.push(Part::Run(std::mem::take(&mut run)));
            }
            out.push(Part::Apps);
            run.apps_before = true;
            run.at_edge = false;
        } else {
            run.elements.push(e);
        }
    }
    if !run.elements.is_empty() {
        run.ends_at_edge = ends_at_edge;
        out.push(Part::Run(run));
    }
    out
}

/// Where the clock stands on the bar (`04` S2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClockAt {
    /// Where the layout puts it.
    #[default]
    Layout,
    /// Not on the bar.
    Off,
    /// Docked at the bar's leading end.
    Leading,
    /// Docked at its trailing end.
    Trailing,
}

impl ClockAt {
    /// Where `clock` asks to stand on a bar whose leading end is on the
    /// right (`rtl`) or the left.
    pub fn of(clock: &vanta_core::clock::Clock, rtl: bool) -> Self {
        use vanta_core::clock::{Corner, Place};
        match (clock.on, clock.place, clock.corner) {
            (false, ..) => Self::Off,
            (true, Place::Bar, _) => Self::Layout,
            (true, Place::Corner, Corner::Right) if rtl => Self::Leading,
            (true, Place::Corner, Corner::Left) if !rtl => Self::Leading,
            (true, Place::Corner, _) => Self::Trailing,
        }
    }
}

/// Which way the bar runs: where its leading end is. VANTA's language has
/// no part in it, as Windows' own taskbar has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Way {
    /// As Windows' taskbar, which its display language says.
    #[default]
    Windows,
    LeftToRight,
    RightToLeft,
}

impl Way {
    pub const ALL: [Self; 3] = [Self::Windows, Self::LeftToRight, Self::RightToLeft];

    /// Its name in the settings.
    pub fn name(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::LeftToRight => "left",
            Self::RightToLeft => "right",
        }
    }

    pub fn named(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|w| w.name() == name)
            .unwrap_or_default()
    }

    pub fn direction(self) -> Direction {
        let right = match self {
            Self::Windows => crate::i18n::windows_reads_right_to_left(),
            Self::LeftToRight => false,
            Self::RightToLeft => true,
        };
        if right {
            Direction::Rtl
        } else {
            Direction::Ltr
        }
    }
}

/// How the bar is laid out, as the settings say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub way: Way,
    pub preset: Preset,
    /// The custom layout.
    pub saved: BarZones,
    pub floating: bool,
    /// At the screen's top, not its bottom.
    pub top: bool,
    /// A floating bar's corners and margins as the look sets them (`04`
    /// S1.8), DIP; `None`: `r.xl` and [`INSET`].
    pub corner: Option<u8>,
    pub margin: Option<u8>,
}

impl Layout {
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            way: Way::named(&s.bar_direction),
            preset: Preset::named(&s.bar_layout),
            saved: s.bar_zones.clone(),
            floating: s.bar_floating,
            top: s.bar_edge == "top",
            corner: s.bar_look.clamped().corner,
            margin: s.bar_look.clamped().margin,
        }
    }

    /// How far a floating bar stands from the screen's edges, DIP: the
    /// look's margin or [`INSET`]; none when it does not float.
    pub fn inset(&self) -> f32 {
        if self.floating {
            self.margin.map_or(INSET, f32::from)
        } else {
            0.0
        }
    }

    /// What each zone holds, Windows' apps aligned to the start
    /// (`start_aligned`) or not.
    pub fn zones(&self, start_aligned: bool) -> Zones {
        Zones::of(self.preset, start_aligned, &self.saved)
    }

    /// Each zone that shows something is a piece of glass of its own, as
    /// wide as what it holds, with nothing beside it.
    pub fn islands(&self) -> bool {
        matches!(self.preset, Preset::Centred | Preset::Split)
    }

    /// The pieces' corner radius on a bar `depth` deep: the look's or
    /// `r.xl`, never more than half the depth, when it floats or is
    /// islands; square otherwise.
    pub fn corner(&self, depth: f32) -> f32 {
        if self.floating || self.islands() {
            self.corner.map_or(radius::XL, f32::from).min(depth / 2.0)
        } else {
            0.0
        }
    }

    /// The room inside a piece's end on a bar `depth` deep whose hover
    /// plates are `plate` high: the piece's radius less the plates' (`02`
    /// §5's nested radius), at least the bar's inset from its top.
    pub fn end_room(&self, depth: f32, plate: f32) -> f32 {
        (self.corner(depth) - radius::SM).max((depth - plate) / 2.0)
    }

    /// The room inside `zone` at its start and its end, on a bar `depth`
    /// deep whose hover plates are `plate` high: [`Layout::end_room`] at a
    /// piece's end not at the screen's edge.
    pub fn room(&self, zone: Zone, depth: f32, plate: f32) -> (f32, f32) {
        let room = self.end_room(depth, plate);
        let (start_end, end_end) = if self.islands() {
            (true, true)
        } else {
            (zone == Zone::Leading, zone == Zone::Trailing)
        };
        let flush_start = !self.floating && zone == Zone::Leading;
        let flush_end = !self.floating && zone == Zone::Trailing;
        let at = |end: bool, flush: bool| if end && !flush { room } else { 0.0 };
        (at(start_end, flush_start), at(end_end, flush_end))
    }

    /// [`Layout::room`] for `zones`: none at the bar's end where the
    /// clock stands (`04` S2: against the screen's edge).
    pub fn room_in(&self, zones: &Zones, zone: Zone, depth: f32, plate: f32) -> (f32, f32) {
        let (start, end) = self.room(zone, depth, plate);
        let at = zones.zone(zone);
        let start = if zone == Zone::Leading && at.first() == Some(&Element::Clock) {
            0.0
        } else {
            start
        };
        let end = if zone == Zone::Trailing && at.last() == Some(&Element::Clock) {
            0.0
        } else {
            end
        };
        (start, end)
    }

    /// Whether `zone` starts at the screen's edge, and ends there.
    pub fn flush(&self, zone: Zone) -> (bool, bool) {
        let at = |z: Zone| !self.floating && zone == z;
        (at(Zone::Leading), at(Zone::Trailing))
    }

    /// The glass of an island `w` wide at `x` on a bar `whole` wide and
    /// `depth` deep, as its place and size in the bar. One at the screen's
    /// edge goes past it by its corners: it is round only where it leaves
    /// the edge.
    pub fn island(&self, (x, w): (f32, f32), whole: f32, depth: f32) -> (f32, f32, f32, f32) {
        if self.floating {
            return (x, 0.0, w, depth);
        }
        let past = self.corner(depth) + 1.0;
        let start = if x < 1.0 { x - past } else { x };
        let end = if x + w > whole - 1.0 {
            x + w + past
        } else {
            x + w
        };
        let y = if self.top { -past } else { 0.0 };
        (start, y, end - start, depth + past)
    }
}

#[cfg(test)]
mod tests {
    use super::Element::*;
    use super::*;

    const DEPTH: f32 = 48.0;
    const PLATE: f32 = 40.0;

    fn saved(leading: &[&str], centre: &[&str], trailing: &[&str]) -> BarZones {
        let v = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect();
        BarZones {
            leading: v(leading),
            centre: v(centre),
            trailing: v(trailing),
        }
    }

    #[test]
    fn windows_is_the_taskbar_as_s1_6_made_it() {
        let centred = Zones::of(Preset::Windows, false, &BarZones::default());
        assert_eq!(centred.zone(Zone::Leading), [Widgets, Weather]);
        assert_eq!(centred.zone(Zone::Centre), [Start, Search, TaskView, Apps]);
        assert_eq!(
            centred.zone(Zone::Trailing),
            [Tray, Language, Status, Clock, Bell, Desktop]
        );
        let start = Zones::of(Preset::Windows, true, &BarZones::default());
        assert_eq!(start.zone(Zone::Leading), [Start, Search, TaskView, Apps]);
        assert!(start.zone(Zone::Centre).is_empty());
        assert_eq!(
            start.zone(Zone::Trailing),
            [Widgets, Weather, Tray, Language, Status, Clock, Bell, Desktop]
        );
    }

    #[test]
    fn centred_keeps_each_side_of_the_apps() {
        // The plan's rule: what was at the leading edge leads the group,
        // the apps in the middle, what was at the trailing edge trails.
        let centred = Zones::of(Preset::Centred, false, &BarZones::default());
        assert!(centred.zone(Zone::Leading).is_empty());
        assert!(centred.zone(Zone::Trailing).is_empty());
        assert_eq!(
            centred.zone(Zone::Centre),
            [
                Widgets, Weather, Start, Search, TaskView, Apps, Tray, Language, Status, Clock,
                Bell
            ]
        );
        let start = Zones::of(Preset::Centred, true, &BarZones::default());
        assert_eq!(
            start.zone(Zone::Centre),
            [
                Start, Search, TaskView, Apps, Widgets, Weather, Tray, Language, Status, Clock,
                Bell
            ]
        );
        // The show-desktop sliver is for the screen's end only.
        assert_eq!(start.find(Desktop), None);
    }

    #[test]
    fn split_has_the_apps_in_the_centre_island() {
        for start in [false, true] {
            let split = Zones::of(Preset::Split, start, &BarZones::default());
            assert_eq!(split, Zones::windows(false));
        }
    }

    #[test]
    fn custom_starts_as_windows_and_keeps_what_was_saved() {
        let fresh = Zones::of(Preset::Custom, false, &BarZones::default());
        assert_eq!(fresh, Zones::windows(false));
        let kept = Zones::of(
            Preset::Custom,
            false,
            &saved(
                &["bell"],
                &["widgets", "start", "apps", "tray"],
                &["language", "status", "desktop"],
            ),
        );
        // Search and Task view were not named: after Start, where Windows
        // has them; the clock (saved before there was one) after the
        // network, volume and battery; the weather (saved before there was
        // one) first in Widgets' zone, Widgets being elsewhere.
        assert_eq!(kept.zone(Zone::Leading), [Weather, Bell]);
        assert_eq!(
            kept.zone(Zone::Centre),
            [Widgets, Start, Search, TaskView, Apps, Tray]
        );
        assert_eq!(
            kept.zone(Zone::Trailing),
            [Language, Status, Clock, Desktop]
        );
    }

    #[test]
    fn custom_drops_unknown_names_and_twins() {
        let kept = Zones::of(
            Preset::Custom,
            false,
            &saved(&["clock?", "apps"], &["apps", "start"], &[]),
        );
        // Widgets was not named: first in its zone, where Windows has it;
        // the weather after it.
        assert_eq!(kept.find(Apps), Some((Zone::Leading, 2)));
        assert_eq!(kept.zone(Zone::Leading), [Widgets, Weather, Apps]);
        // Each element once, all of them there.
        let all: Vec<Element> = Zone::ALL
            .into_iter()
            .flat_map(|z| kept.zone(z).to_vec())
            .collect();
        assert_eq!(all.len(), Element::ALL.len());
        for e in Element::ALL {
            assert!(all.contains(&e), "{e:?}");
        }
    }

    #[test]
    fn saved_zones_read_back_the_same() {
        let zones = Zones::windows(false).moved(Bell, Zone::Centre, 0);
        let again = Zones::of(Preset::Custom, false, &zones.to_saved());
        assert_eq!(again, zones);
    }

    #[test]
    fn moving_takes_the_element_from_where_it_was() {
        let zones = Zones::windows(false);
        let moved = zones.moved(Widgets, Zone::Trailing, 6);
        assert_eq!(moved.zone(Zone::Leading), [Weather]);
        assert_eq!(moved.zone(Zone::Trailing).last(), Some(&Widgets));
        // Within its own zone: the index counts without it.
        let within = zones.moved(Start, Zone::Centre, 3);
        assert_eq!(within.zone(Zone::Centre), [Search, TaskView, Apps, Start]);
        // Past the end: at the end.
        let far = zones.moved(Tray, Zone::Leading, 99);
        assert_eq!(far.zone(Zone::Leading), [Widgets, Weather, Tray]);
    }

    /// The weather off, the bar shows fewer than the layout has: a move
    /// there keeps it where it was.
    #[test]
    fn a_move_keeps_the_place_of_what_does_not_show() {
        let all = Zones::windows(false);
        let shown = all.with_weather(false);
        let moved = all.moved_among(&shown, Start, Zone::Leading, 1);
        assert_eq!(moved.zone(Zone::Leading), [Widgets, Start, Weather]);
        assert_eq!(moved.zone(Zone::Centre), [Search, TaskView, Apps]);
        // To the front, and after the last that shows.
        let first = all.moved_among(&shown, Bell, Zone::Leading, 0);
        assert_eq!(first.zone(Zone::Leading), [Bell, Widgets, Weather]);
        let last = all.moved_among(&shown, Tray, Zone::Centre, 99);
        assert_eq!(
            last.zone(Zone::Centre),
            [Start, Search, TaskView, Apps, Tray]
        );
        // A zone that looks empty.
        let lone = Zones::new(vec![Weather], vec![Start], vec![Apps]);
        let into = lone.moved_among(&lone.with_weather(false), Start, Zone::Leading, 0);
        assert_eq!(into.zone(Zone::Leading), [Weather, Start]);
    }

    #[test]
    fn gaps_are_windows_own_between_its_neighbours() {
        assert_eq!(gap(Start, Search), 0.0);
        assert_eq!(gap(TaskView, Apps), 0.0);
        assert_eq!(gap(Widgets, Tray), AREA_GAP);
        assert_eq!(gap(Tray, Language), 0.0);
        assert_eq!(gap(Language, Status), STATUS_GAP);
        assert_eq!(gap(Status, Bell), BELL_GAP);
        assert_eq!(gap(Status, Clock), BELL_GAP);
        assert_eq!(gap(Clock, Bell), STATUS_GAP);
        assert_eq!(gap(Clock, Desktop), DESKTOP_GAP);
        assert_eq!(gap(Bell, Desktop), DESKTOP_GAP);
        // Not side by side on Windows' taskbar: app-wide next to the
        // notification area's, either way round.
        assert_eq!(gap(Apps, Tray), AREA_GAP);
        assert_eq!(gap(Desktop, Widgets), AREA_GAP);
        assert_eq!(gap(Apps, Desktop), AREA_GAP);
    }

    #[test]
    fn the_weather_follows_widgets_and_goes_when_off() {
        let start = Zones::windows(true);
        assert_eq!(start.find(Weather), Some((Zone::Trailing, 1)));
        let off = Zones::windows(false).with_weather(false);
        assert_eq!(off.find(Weather), None);
        assert_eq!(off.zone(Zone::Leading), [Widgets]);
        assert_eq!(
            Zones::windows(false).with_weather(true),
            Zones::windows(false)
        );
        // Widgets is app-wide, the weather is not: Windows' room between.
        assert_eq!(gap(Widgets, Weather), AREA_GAP);
        assert_eq!(Element::named("weather"), Some(Weather));
    }

    #[test]
    fn the_clock_docks_or_goes_to_the_screens_edge_at_the_bars_end() {
        let windows = Zones::windows(false);
        // Where Windows' is: it stays.
        assert_eq!(windows.with_clock(ClockAt::Layout), windows);
        let off = windows.with_clock(ClockAt::Off);
        assert_eq!(off.find(Clock), None);
        assert_eq!(
            off.zone(Zone::Trailing),
            [Tray, Language, Status, Bell, Desktop]
        );
        let docked = windows.with_clock(ClockAt::Trailing);
        assert_eq!(docked.zone(Zone::Trailing).last(), Some(&Clock));
        let docked = windows.with_clock(ClockAt::Leading);
        assert_eq!(docked.zone(Zone::Leading), [Clock, Widgets, Weather]);
        // Last of the centre with nothing after it: against the trailing
        // edge.
        let last = Zones::new(vec![Widgets], vec![Start, Apps, Clock], Vec::new());
        assert_eq!(
            last.with_clock(ClockAt::Layout),
            Zones::new(vec![Widgets], vec![Start, Apps], vec![Clock])
        );
        // First with nothing before it: against the leading edge.
        let first = Zones::new(Vec::new(), vec![Clock, Start, Apps], vec![Tray]);
        assert_eq!(
            first.with_clock(ClockAt::Layout),
            Zones::new(vec![Clock], vec![Start, Apps], vec![Tray])
        );
        // Last but with the trailing zone holding something: it stays.
        let kept = Zones::new(Vec::new(), vec![Apps, Clock], vec![Tray]);
        assert_eq!(kept.with_clock(ClockAt::Layout), kept);
    }

    #[test]
    fn a_floating_bar_has_no_room_at_the_clocks_end() {
        let layout = Layout {
            floating: true,
            ..Layout::default()
        };
        let docked = Zones::windows(false).with_clock(ClockAt::Trailing);
        let (_, end) = layout.room_in(&docked, Zone::Trailing, DEPTH, PLATE);
        assert_eq!(end, 0.0);
        let (start, _) = layout.room_in(&docked, Zone::Leading, DEPTH, PLATE);
        assert!(start > 0.0);
        let windows = Zones::windows(false);
        let (_, end) = layout.room_in(&windows, Zone::Trailing, DEPTH, PLATE);
        assert!(end > 0.0, "the sliver is last");
        let leading = Zones::windows(false).with_clock(ClockAt::Leading);
        let (start, _) = layout.room_in(&leading, Zone::Leading, DEPTH, PLATE);
        assert_eq!(start, 0.0);
    }

    #[test]
    fn the_corners_follow_the_bars_direction() {
        use vanta_core::clock::{Clock as Model, Corner, Place};
        let at = |place, corner, rtl| {
            let c = Model {
                place,
                corner,
                ..Model::default()
            };
            ClockAt::of(&c, rtl)
        };
        assert_eq!(at(Place::Bar, Corner::Right, false), ClockAt::Layout);
        assert_eq!(at(Place::Corner, Corner::Right, false), ClockAt::Trailing);
        assert_eq!(at(Place::Corner, Corner::Left, false), ClockAt::Leading);
        assert_eq!(at(Place::Corner, Corner::Right, true), ClockAt::Leading);
        assert_eq!(at(Place::Corner, Corner::Left, true), ClockAt::Trailing);
        let off = Model {
            on: false,
            ..Model::default()
        };
        assert_eq!(ClockAt::of(&off, false), ClockAt::Off);
    }

    #[test]
    fn a_zone_is_runs_round_the_apps() {
        let zone = [Widgets, Start, Apps, Tray, Bell];
        assert_eq!(
            parts(&zone, (true, true)),
            [
                Part::Run(Run {
                    elements: vec![Widgets, Start],
                    apps_before: false,
                    apps_after: true,
                    at_edge: true,
                    ends_at_edge: false,
                }),
                Part::Apps,
                Part::Run(Run {
                    elements: vec![Tray, Bell],
                    apps_before: true,
                    apps_after: false,
                    at_edge: false,
                    ends_at_edge: true,
                }),
            ]
        );
        assert_eq!(parts(&[Apps], (false, false)), [Part::Apps]);
        assert!(parts(&[], (true, true)).is_empty());
    }

    /// The bar runs as Windows' taskbar does until it is told otherwise,
    /// whatever VANTA's language is.
    #[test]
    fn the_bar_runs_as_windows_does_or_as_it_is_told() {
        let way = |name: &str| {
            let mut s = Settings::default();
            name.clone_into(&mut s.bar_direction);
            Layout::from_settings(&s).way
        };
        assert_eq!(
            Layout::from_settings(&Settings::default()).way,
            Way::Windows
        );
        for w in Way::ALL {
            assert_eq!(way(w.name()), w);
        }
        assert_eq!(way("sideways"), Way::Windows);
        for (windows, runs) in [(false, Direction::Ltr), (true, Direction::Rtl)] {
            crate::i18n::pretend_windows_reads(Some(windows));
            for language in ["en", "ar"] {
                crate::i18n::set_language(language);
                assert_eq!(Way::Windows.direction(), runs, "{language}");
                assert_eq!(Way::LeftToRight.direction(), Direction::Ltr);
                assert_eq!(Way::RightToLeft.direction(), Direction::Rtl);
            }
        }
        crate::i18n::set_language("en");
        crate::i18n::pretend_windows_reads(None);
    }

    #[test]
    fn settings_name_the_presets() {
        for p in Preset::ALL {
            assert_eq!(Preset::named(p.name()), p);
        }
        assert_eq!(Preset::named("anything"), Preset::Windows);
        for e in Element::ALL {
            assert_eq!(Element::named(e.name()), Some(e));
        }
        let s = Settings::default();
        let layout = Layout::from_settings(&s);
        assert_eq!(layout.preset, Preset::Windows);
        assert!(!layout.floating);
        assert!(!layout.top);
    }

    #[test]
    fn a_full_width_bar_is_flush_as_s1_6_made_it() {
        let full = Layout::default();
        assert_eq!(full.corner(DEPTH), 0.0);
        for z in Zone::ALL {
            assert_eq!(full.room(z, DEPTH, PLATE), (0.0, 0.0), "{z:?}");
        }
        assert_eq!(full.flush(Zone::Leading), (true, false));
        assert_eq!(full.flush(Zone::Centre), (false, false));
        assert_eq!(full.flush(Zone::Trailing), (false, true));
    }

    #[test]
    fn a_floating_bar_is_rounded_with_room_at_its_ends() {
        let floating = Layout {
            floating: true,
            ..Layout::default()
        };
        // r.xl, but no more than half the depth.
        assert_eq!(floating.corner(DEPTH), DEPTH / 2.0);
        assert_eq!(floating.corner(64.0), radius::XL);
        let room = DEPTH / 2.0 - radius::SM;
        assert_eq!(floating.room(Zone::Leading, DEPTH, PLATE), (room, 0.0));
        assert_eq!(floating.room(Zone::Centre, DEPTH, PLATE), (0.0, 0.0));
        assert_eq!(floating.room(Zone::Trailing, DEPTH, PLATE), (0.0, room));
        assert_eq!(floating.flush(Zone::Leading), (false, false));
    }

    #[test]
    fn an_island_at_the_edge_is_round_only_where_it_leaves_it() {
        let mut centred = Layout {
            preset: Preset::Centred,
            ..Layout::default()
        };
        assert!(centred.islands());
        let c = centred.corner(DEPTH);
        assert!(c > 0.0);
        let past = c + 1.0;
        // In the middle: past the screen's bottom only.
        assert_eq!(
            centred.island((400.0, 200.0), 1000.0, DEPTH),
            (400.0, 0.0, 200.0, DEPTH + past)
        );
        // At either end: past that side too.
        assert_eq!(
            centred.island((0.0, 200.0), 1000.0, DEPTH),
            (-past, 0.0, 200.0 + past, DEPTH + past)
        );
        assert_eq!(
            centred.island((800.0, 200.0), 1000.0, DEPTH),
            (800.0, 0.0, 200.0 + past, DEPTH + past)
        );
        centred.top = true;
        assert_eq!(centred.island((400.0, 200.0), 1000.0, DEPTH).1, -past);
        centred.floating = true;
        assert_eq!(
            centred.island((0.0, 200.0), 1000.0, DEPTH),
            (0.0, 0.0, 200.0, DEPTH)
        );
    }

    #[test]
    fn split_islands_have_room_where_they_are_not_at_the_edge() {
        let split = Layout {
            preset: Preset::Split,
            ..Layout::default()
        };
        let room = DEPTH / 2.0 - radius::SM;
        assert_eq!(split.room(Zone::Leading, DEPTH, PLATE), (0.0, room));
        assert_eq!(split.room(Zone::Centre, DEPTH, PLATE), (room, room));
        assert_eq!(split.room(Zone::Trailing, DEPTH, PLATE), (room, 0.0));
        let floating = Layout {
            floating: true,
            ..split
        };
        for z in Zone::ALL {
            assert_eq!(floating.room(z, DEPTH, PLATE), (room, room), "{z:?}");
        }
    }
}
