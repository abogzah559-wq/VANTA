//! Options that cannot both hold, or that get in each other's way
//! (`07` P0): one table of rules, each joining two parties (two of
//! VANTA's options, or an option and another program) with what it does
//! ([`Effect`]) and the sentence the options' rows show.
//!
//! What VANTA does now is given as [`Now`]: which options are on, where
//! its surfaces stand, its shortcuts, the tweaks on, the programs running.
//! [`found`] lists the rules that hold in it, and [`about`] what one
//! option's row shows of them.
//!
//! Each option also says what it holds ([`claims`]): the Windows targets
//! it writes through the ledger, the keys it takes, the part of a screen's
//! edge it stands on, a window style, an audio endpoint. Whenever two
//! options hold the same thing, a rule must join them: the property test
//! over every [`Now`] makes adding an option that shares something
//! without a rule fail, so each pair is decided once, here.
//!
//! 0.1.0's check against other programs (`apps/vanta/src/conflicts.rs`)
//! is the table's start: its programs are set against the options that
//! followed what they fought (`_dev/decisions.md`).

use crate::ledger::Target;
use crate::overlay::Place;
use crate::shortcut::{Action, Shortcut, ALL_ACTIONS, PANIC};

/// What a rule does to the two parties it joins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The second cannot be put on while the first holds: its control is
    /// greyed out and says why.
    Blocked,
    /// One takes the other's place: the other does nothing while it holds.
    Overrides,
    /// Both hold, but they get in each other's way.
    Warns,
}

/// One of VANTA's options that the rules know (each page tells the table
/// which row shows it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    /// The VANTA bar.
    Bar,
    /// The VANTA bar's position: its edge of the screen.
    BarPosition,
    /// The overlay's place on its screen (the island grows from it).
    OverlayPlace,
    /// VANTA's clock over Windows' taskbar, while the bar is off.
    FreeClock,
    /// The widgets panel.
    WidgetsPanel,
    /// Advanced's Experimental Explorer styling.
    ExplorerStyling,
    /// Windows' taskbar hides only while a window fills its screen.
    TaskbarForFull,
    /// Ctrl + Shift + wheel makes a window see-through.
    SeeThrough,
    /// A shortcut of VANTA's.
    Shortcut(Action),
    /// A tweak of the catalog, by its id.
    Tweak(&'static str),
}

impl Feature {
    /// Its name in the rows' captions (English; the app translates it).
    /// A shortcut is named by what it does, a tweak by its title.
    pub fn name(self) -> &'static str {
        match self {
            Feature::Bar => "VANTA bar",
            Feature::BarPosition => "The VANTA bar's position",
            Feature::OverlayPlace => "The overlay's place",
            Feature::FreeClock => "Without the VANTA bar",
            Feature::WidgetsPanel => "Widgets panel",
            Feature::ExplorerStyling => "Experimental Explorer styling",
            Feature::TaskbarForFull => "Taskbar hides for full windows",
            Feature::SeeThrough => "Ctrl + Shift + wheel: see-through windows",
            Feature::Shortcut(a) => shortcut_name(a),
            Feature::Tweak(id) => crate::tweaks::catalog::find(id).map_or(id, |t| t.title),
        }
    }
}

/// A shortcut's name in the captions.
fn shortcut_name(a: Action) -> &'static str {
    match a {
        Action::Overlay => "The overlay's shortcut",
        Action::Microphone => "The microphone's shortcut",
        Action::HoldToTalk => "The push-to-talk shortcut",
        Action::HoldToMute => "The push-to-mute shortcut",
        Action::MicrophoneRaw => "The microphone processing's shortcut",
        Action::ControlCenter => "The shortcut that opens VANTA",
        Action::Settings => "The shortcut that opens Settings",
        Action::Status => "The shortcut that opens Status",
        Action::Recording => "The logging shortcut",
        Action::OverlayLock => "The overlay lock's shortcut",
        Action::CapturePanel => "The capture panel's shortcut",
        Action::Gallery => "The gallery's shortcut",
        Action::SaveReplay => "The instant replay's shortcut",
        Action::SaveHalfMinute => "The 30-second clip's shortcut",
        Action::SaveMinute => "The one-minute clip's shortcut",
        Action::SaveFiveMinutes => "The 5-minute clip's shortcut",
        Action::RecordVideo => "The recording shortcut",
        Action::HoldRecording => "The shortcut that pauses a recording",
        Action::MarkRecording => "The shortcut that marks a moment",
        Action::MutePc => "The shortcut that mutes the PC in videos",
        Action::MuteVoice => "The shortcut that mutes you in videos",
        Action::Screenshot => "The screenshot shortcut",
        Action::ScreenshotPart => "The shortcut for a picture of a part",
        Action::ScreenshotWindow => "The shortcut for a picture of a window",
        Action::PinOnTop => "The keep-on-top shortcut",
        Action::Widgets => "The widgets panel's shortcut",
        Action::Island => "The island's shortcut",
    }
}

/// A party to a rule: an option of VANTA's, its panic key, or another
/// program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Party {
    Feature(Feature),
    /// The guard's key that gives everything back ([`PANIC`]): fixed.
    Panic,
    /// Another program, by its process name (lower case) and the name
    /// people know it by.
    Program {
        exe: &'static str,
        name: &'static str,
    },
}

impl Party {
    /// Its name in the rows' captions (English; the app translates a
    /// feature's, a program's stays as it is).
    pub fn name(self) -> &'static str {
        match self {
            Party::Feature(f) => f.name(),
            Party::Panic => "VANTA's panic key",
            Party::Program { name, .. } => name,
        }
    }
}

/// An edge of a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

/// Which part of an edge: its start is its left or its top end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Whole,
    Start,
    Middle,
    End,
}

/// Which screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// Every screen.
    All,
    /// The main one.
    Main,
    /// The n-th from the left (1 is the leftmost).
    Nth(u8),
}

/// What a surface is placed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    /// The whole screen, over everything (the overlay).
    Screen,
    /// A strip at the edge kept out of the work area (the VANTA bar,
    /// Windows' taskbar).
    Strip,
    /// The work area, inside the strips.
    WorkArea,
}

/// Part of a screen's edge that something of VANTA's stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub screen: Screen,
    pub edge: Edge,
    pub part: Part,
    pub room: Room,
}

/// What an option holds that another may hold too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Claim {
    /// A Windows target it writes through the ledger.
    Target(Target),
    /// The keys it takes.
    Hotkey(Shortcut),
    /// Where it stands.
    Area(Area),
    /// A window style it sets on other programs' windows.
    WindowStyle(&'static str),
    /// An audio endpoint it keeps in a state (none today).
    AudioEndpoint(&'static str),
}

/// What VANTA does now, as the rules read it.
#[derive(Clone, Debug, Default)]
pub struct Now {
    /// The VANTA bar is on.
    pub bar: bool,
    /// Its edge (top or bottom).
    pub bar_edge: Option<Edge>,
    /// The overlay shows at the desktop (on, and not only in games).
    pub overlay: bool,
    pub overlay_place: Place,
    /// The overlay's screen: 0 the main one, otherwise the n-th from the
    /// left (its setting).
    pub overlay_screen: u8,
    /// The main screen's number from the left (1 the leftmost; 0 unknown).
    pub main_from_left: u8,
    /// VANTA's clock over Windows' taskbar is chosen (it shows only while
    /// the bar is off).
    pub free_clock: bool,
    /// Where Windows' notification area is: the clock's place then.
    pub tray: Option<(Edge, Part)>,
    /// The widgets panel is on.
    pub panel: bool,
    /// The side it opens on (right in English, left in Arabic).
    pub panel_side: Option<Edge>,
    /// Explorer styling is on.
    pub explorer_styling: bool,
    /// Windows' taskbar hides for full windows (chosen; it waits while the
    /// bar is on).
    pub taskbar_for_full: bool,
    /// Ctrl + Shift + wheel makes windows see-through.
    pub see_through: bool,
    /// Each action's keys.
    pub shortcuts: Vec<(Action, Shortcut)>,
    /// The tweaks on, by id.
    pub tweaks: Vec<&'static str>,
    /// The programs running, by process name (lower case).
    pub running: Vec<String>,
}

impl Now {
    fn screen(&self, n: u8) -> Screen {
        if n == 0 || n == self.main_from_left {
            Screen::Main
        } else {
            Screen::Nth(n)
        }
    }

    /// The parts of the edges the overlay's plate stands on.
    fn overlay_areas(&self) -> Vec<Area> {
        let screen = self.screen(self.overlay_screen);
        let part = |v: i32| match v {
            -1 => Part::Start,
            0 => Part::Middle,
            _ => Part::End,
        };
        let (x, y) = self.overlay_place.at();
        let mut out = Vec::new();
        if y != 0 {
            let edge = if y < 0 { Edge::Top } else { Edge::Bottom };
            out.push(Area {
                screen,
                edge,
                part: part(x),
                room: Room::Screen,
            });
        }
        if x != 0 {
            let edge = if x < 0 { Edge::Left } else { Edge::Right };
            out.push(Area {
                screen,
                edge,
                part: part(y),
                room: Room::Screen,
            });
        }
        out
    }

    /// As now with the switch `feature` turned on; none when it is on
    /// already or is not a switch.
    pub fn with_on(&self, feature: Feature) -> Option<Now> {
        let mut on = self.clone();
        let flag = match feature {
            Feature::Bar => &mut on.bar,
            Feature::FreeClock => &mut on.free_clock,
            Feature::WidgetsPanel => &mut on.panel,
            Feature::ExplorerStyling => &mut on.explorer_styling,
            Feature::TaskbarForFull => &mut on.taskbar_for_full,
            Feature::SeeThrough => &mut on.see_through,
            Feature::Tweak(id) => {
                if on.tweaks.contains(&id) {
                    return None;
                }
                on.tweaks.push(id);
                return Some(on);
            }
            Feature::BarPosition | Feature::OverlayPlace | Feature::Shortcut(_) => return None,
        };
        if *flag {
            return None;
        }
        *flag = true;
        Some(on)
    }

    fn running(&self, exe: &str) -> bool {
        self.running.iter().any(|r| r == exe)
    }

    fn keys(&self, a: Action) -> Option<Shortcut> {
        self.shortcuts
            .iter()
            .find(|(b, _)| *b == a)
            .map(|&(_, chord)| chord)
    }
}

/// Whether two areas meet: the same screen and edge, either takes the
/// whole edge or both the same part of it, and neither is in the work
/// area while the other is on a strip kept out of it.
pub fn meet(a: Area, b: Area) -> bool {
    let rooms = !matches!(
        (a.room, b.room),
        (Room::Strip, Room::WorkArea) | (Room::WorkArea, Room::Strip)
    );
    let screens = match (a.screen, b.screen) {
        (Screen::All, _) | (_, Screen::All) => true,
        (x, y) => x == y,
    };
    rooms
        && screens
        && a.edge == b.edge
        && (a.part == Part::Whole || b.part == Part::Whole || a.part == b.part)
}

/// Whether two claims are the same thing (registry names and paths as
/// Windows compares them: case aside).
pub fn same(a: &Claim, b: &Claim) -> bool {
    match (a, b) {
        (Claim::Target(x), Claim::Target(y)) => same_target(x, y),
        (Claim::Area(x), Claim::Area(y)) => meet(*x, *y),
        (x, y) => x == y,
    }
}

fn same_target(a: &Target, b: &Target) -> bool {
    let path = |p: &std::path::Path| p.to_string_lossy().to_lowercase();
    match (a, b) {
        (
            Target::Registry { hive, key, name },
            Target::Registry {
                hive: h,
                key: k,
                name: n,
            },
        ) => hive == h && key.eq_ignore_ascii_case(k) && name.eq_ignore_ascii_case(n),
        (Target::Service { name }, Target::Service { name: n }) => name.eq_ignore_ascii_case(n),
        (Target::File { path: p }, Target::File { path: q })
        | (Target::ShortcutIcon { path: p }, Target::ShortcutIcon { path: q }) => {
            path(p) == path(q)
        }
        (x, y) => x == y,
    }
}

/// What the VANTA bar writes through the ledger (`vanta-shell`'s
/// takeover: auto-hide, so the hidden taskbar gives up its room).
pub fn bar_targets() -> Vec<Target> {
    vec![Target::TaskbarAutoHide]
}

/// What each option holds now.
pub fn claims(now: &Now) -> Vec<(Party, Claim)> {
    let mut out = Vec::new();
    let feature = |f| Party::Feature(f);
    if now.bar {
        for t in bar_targets() {
            out.push((feature(Feature::Bar), Claim::Target(t)));
        }
        if let Some(edge) = now.bar_edge {
            out.push((
                feature(Feature::BarPosition),
                Claim::Area(Area {
                    screen: Screen::All,
                    edge,
                    part: Part::Whole,
                    room: Room::Strip,
                }),
            ));
        }
    }
    if now.overlay {
        for a in now.overlay_areas() {
            out.push((feature(Feature::OverlayPlace), Claim::Area(a)));
        }
    }
    if now.free_clock && !now.bar {
        if let Some((edge, part)) = now.tray {
            out.push((
                feature(Feature::FreeClock),
                Claim::Area(Area {
                    screen: Screen::All,
                    edge,
                    part,
                    room: Room::Strip,
                }),
            ));
        }
    }
    if now.panel {
        if let Some(edge) = now.panel_side {
            out.push((
                feature(Feature::WidgetsPanel),
                Claim::Area(Area {
                    screen: Screen::Main,
                    edge,
                    part: Part::Whole,
                    room: Room::WorkArea,
                }),
            ));
        }
    }
    if now.taskbar_for_full {
        out.push((
            feature(Feature::TaskbarForFull),
            Claim::Target(Target::TaskbarAutoHide),
        ));
    }
    if now.see_through {
        out.push((
            feature(Feature::SeeThrough),
            Claim::WindowStyle("WS_EX_LAYERED"),
        ));
    }
    for &(a, chord) in &now.shortcuts {
        out.push((feature(Feature::Shortcut(a)), Claim::Hotkey(chord)));
        if a == Action::PinOnTop {
            out.push((
                feature(Feature::Shortcut(a)),
                Claim::WindowStyle("WS_EX_TOPMOST"),
            ));
        }
    }
    out.push((Party::Panic, Claim::Hotkey(PANIC)));
    for &id in &now.tweaks {
        if let Some(t) = crate::tweaks::catalog::find(id) {
            for c in crate::ledger::tweak_changes(&t, true) {
                out.push((feature(Feature::Tweak(id)), Claim::Target(c.target)));
            }
        }
    }
    out
}

/// Who a rule's side may be.
#[derive(Clone, Copy, Debug)]
pub enum Who {
    One(Party),
    /// Any of VANTA's shortcuts.
    AnyShortcut,
}

impl Who {
    fn parties(self) -> Vec<Party> {
        match self {
            Who::One(p) => vec![p],
            Who::AnyShortcut => ALL_ACTIONS
                .into_iter()
                .map(|a| Party::Feature(Feature::Shortcut(a)))
                .collect(),
        }
    }
}

/// One rule: `a` and `b`, what it does, the sentence the rows show
/// (English; the app translates it), and whether it holds now between two
/// parties its sides name.
#[derive(Clone, Copy)]
pub struct Rule {
    pub a: Who,
    pub b: Who,
    pub effect: Effect,
    pub says: &'static str,
    pub holds: fn(&Seen, Party, Party) -> bool,
}

/// What a rule is asked in: [`Now`] and the claims in it, worked out once.
pub struct Seen<'a> {
    pub now: &'a Now,
    pub claims: Vec<(Party, Claim)>,
}

/// A rule holding now between `a` and `b`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub a: Party,
    pub b: Party,
    pub effect: Effect,
    pub says: &'static str,
}

const fn feature(f: Feature) -> Who {
    Who::One(Party::Feature(f))
}

const fn program(exe: &'static str, name: &'static str) -> Who {
    Who::One(Party::Program { exe, name })
}

/// Two parties' claims meet.
fn share(seen: &Seen, a: Party, b: Party) -> bool {
    let claims = &seen.claims;
    claims.iter().filter(|(p, _)| *p == a).any(|(_, x)| {
        claims
            .iter()
            .filter(|(p, _)| *p == b)
            .any(|(_, y)| same(x, y))
    })
}

/// `b` is a program that runs while the bar is on.
fn bar_and(seen: &Seen, _: Party, b: Party) -> bool {
    let now = seen.now;
    now.bar && matches!(b, Party::Program { exe, .. } if now.running(exe))
}

/// `b` is a program that runs while Explorer styling is on.
fn styling_and(seen: &Seen, _: Party, b: Party) -> bool {
    let now = seen.now;
    now.explorer_styling && matches!(b, Party::Program { exe, .. } if now.running(exe))
}

/// Both are on.
fn both_on(seen: &Seen, a: Party, b: Party) -> bool {
    let on = |p| matches!(p, Party::Feature(f) if seen.now.with_on(f).is_none());
    on(a) && on(b)
}

/// Two shortcuts set to the same keys.
fn same_keys(seen: &Seen, a: Party, b: Party) -> bool {
    let now = seen.now;
    let keys = |p| match p {
        Party::Feature(Feature::Shortcut(a)) => now.keys(a),
        Party::Panic => Some(PANIC),
        _ => None,
    };
    matches!((keys(a), keys(b)), (Some(x), Some(y)) if x == y)
}

const TASKBAR: &str =
    "It changes Windows' taskbar, which the VANTA bar hides; the two can fight over it. Close it while the bar is on.";
const DOCK: &str = "Two bars on one screen sit on top of each other. Close one of them.";
const SAME_EDGE: &str =
    "Both stand on the same part of the screen's edge and cover each other. Move one of them.";

/// The table.
pub const RULES: &[Rule] = &[
    // Keys: one chord is one action's (`RegisterHotKey` gives it to the
    // first that asks).
    Rule {
        a: Who::AnyShortcut,
        b: Who::AnyShortcut,
        effect: Effect::Blocked,
        says: "Both are set to the same keys, and only one can have them. Give one other keys.",
        holds: same_keys,
    },
    Rule {
        a: Who::AnyShortcut,
        b: Who::One(Party::Panic),
        effect: Effect::Blocked,
        says: "Ctrl+Alt+Shift+V is VANTA's panic key, which gives back everything VANTA changed. Give this other keys.",
        holds: same_keys,
    },
    // Screen edges.
    Rule {
        a: feature(Feature::BarPosition),
        b: feature(Feature::OverlayPlace),
        effect: Effect::Warns,
        says: SAME_EDGE,
        holds: share,
    },
    Rule {
        a: feature(Feature::OverlayPlace),
        b: feature(Feature::WidgetsPanel),
        effect: Effect::Warns,
        says: "The overlay stands on the side the widgets panel opens on and covers part of it. Move the overlay.",
        holds: share,
    },
    Rule {
        a: feature(Feature::OverlayPlace),
        b: feature(Feature::FreeClock),
        effect: Effect::Warns,
        says: SAME_EDGE,
        holds: share,
    },
    // Windows' taskbar, which the bar hides.
    Rule {
        a: feature(Feature::Bar),
        b: feature(Feature::TaskbarForFull),
        effect: Effect::Overrides,
        says: "While the VANTA bar is on, Windows' taskbar stays hidden, and hiding it for full windows waits until the bar is off.",
        holds: both_on,
    },
    // Other programs (0.1.0's).
    Rule {
        a: feature(Feature::Bar),
        b: program("translucenttb.exe", "TranslucentTB"),
        effect: Effect::Warns,
        says: TASKBAR,
        holds: bar_and,
    },
    Rule {
        a: feature(Feature::Bar),
        b: program("startallbackcfg.exe", "StartAllBack"),
        effect: Effect::Warns,
        says: "It replaces Windows' taskbar, which the VANTA bar takes the place of. Use one of them.",
        holds: bar_and,
    },
    Rule {
        a: feature(Feature::Bar),
        b: program("windhawk.exe", "Windhawk"),
        effect: Effect::Warns,
        says: "If one of its mods changes the taskbar, it and the VANTA bar can fight over it. Turn that mod off while the VANTA bar is on.",
        holds: bar_and,
    },
    Rule {
        a: feature(Feature::ExplorerStyling),
        b: program("windhawk.exe", "Windhawk"),
        effect: Effect::Warns,
        says: "If one of its mods styles the Start menu or File Explorer, the two fight over them. Turn that mod off, or this styling.",
        holds: styling_and,
    },
    Rule {
        a: feature(Feature::Bar),
        b: program("rocketdock.exe", "RocketDock"),
        effect: Effect::Warns,
        says: DOCK,
        holds: bar_and,
    },
    Rule {
        a: feature(Feature::Bar),
        b: program("objectdock.exe", "ObjectDock"),
        effect: Effect::Warns,
        says: DOCK,
        holds: bar_and,
    },
    Rule {
        a: feature(Feature::Bar),
        b: program("nexus.exe", "Winstep Nexus"),
        effect: Effect::Warns,
        says: DOCK,
        holds: bar_and,
    },
];

/// The programs the table knows, by process name (lower case): the only
/// ones worth looking for.
pub fn programs() -> Vec<&'static str> {
    let mut out = Vec::new();
    for r in RULES {
        for w in [r.a, r.b] {
            if let Who::One(Party::Program { exe, .. }) = w {
                if !out.contains(&exe) {
                    out.push(exe);
                }
            }
        }
    }
    out
}

/// Every rule holding now, each pair of parties once.
pub fn found(now: &Now) -> Vec<Found> {
    found_in(RULES, now)
}

/// [`found`] with these rules.
pub fn found_in(rules: &[Rule], now: &Now) -> Vec<Found> {
    let seen = Seen {
        now,
        claims: claims(now),
    };
    let mut out: Vec<Found> = Vec::new();
    for r in rules {
        for a in r.a.parties() {
            for b in r.b.parties() {
                let twice = out
                    .iter()
                    .any(|f| (f.a == a && f.b == b) || (f.a == b && f.b == a));
                if a != b && !twice && (r.holds)(&seen, a, b) {
                    out.push(Found {
                        a,
                        b,
                        effect: r.effect,
                        says: r.says,
                    });
                }
            }
        }
    }
    out
}

/// What `feature`'s row shows of `found`: each rule it is in, with the
/// other party.
pub fn about(feature: Feature, found: &[Found]) -> Vec<(Party, Found)> {
    let me = Party::Feature(feature);
    found
        .iter()
        .filter_map(|f| {
            if f.a == me {
                Some((f.b, *f))
            } else if f.b == me {
                Some((f.a, *f))
            } else {
                None
            }
        })
        .collect()
}

/// The rule that would block `feature` were it turned on now, with the
/// other party: a switch is greyed out while one does. None while it is
/// on (both rows then show the rule's caption) or for an option that is
/// not a switch (keys are refused as they are chosen, `P5`).
pub fn blocked_if_on(now: &Now, feature: Feature) -> Option<(Party, Found)> {
    blocked_if_on_in(RULES, now, feature)
}

/// [`blocked_if_on`] with these rules.
pub fn blocked_if_on_in(rules: &[Rule], now: &Now, feature: Feature) -> Option<(Party, Found)> {
    let on = now.with_on(feature)?;
    let before = found_in(rules, now);
    about(feature, &found_in(rules, &on))
        .into_iter()
        .find(|(_, f)| f.effect == Effect::Blocked && !before.contains(f))
}

#[cfg(test)]
mod tests;
