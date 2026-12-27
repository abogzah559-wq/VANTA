use super::*;
use crate::shortcut::Mods;
use proptest::prelude::*;

const PLACES: [Place; 8] = [
    Place::TopLeft,
    Place::Top,
    Place::TopRight,
    Place::Left,
    Place::Right,
    Place::BottomLeft,
    Place::Bottom,
    Place::BottomRight,
];

fn joined(found: &[Found], a: Party, b: Party) -> bool {
    found
        .iter()
        .any(|f| (f.a == a && f.b == b) || (f.a == b && f.b == a))
}

fn bar_at(edge: Edge) -> Now {
    Now {
        bar: true,
        bar_edge: Some(edge),
        ..Now::default()
    }
}

fn overlay_at(now: Now, place: Place) -> Now {
    Now {
        overlay: true,
        overlay_place: place,
        ..now
    }
}

const POSITION: Party = Party::Feature(Feature::BarPosition);
const OVERLAY: Party = Party::Feature(Feature::OverlayPlace);
const PANEL: Party = Party::Feature(Feature::WidgetsPanel);

#[test]
fn the_overlay_on_the_bars_edge_warns_both_rows() {
    for place in PLACES {
        let top = matches!(place, Place::TopLeft | Place::Top | Place::TopRight);
        let found = found(&overlay_at(bar_at(Edge::Top), place));
        assert_eq!(joined(&found, POSITION, OVERLAY), top, "{place:?}");
        if top {
            let mine = about(Feature::BarPosition, &found);
            assert_eq!(mine.len(), 1);
            assert_eq!(mine[0].0, OVERLAY);
            assert_eq!(mine[0].1.effect, Effect::Warns);
            assert_eq!(about(Feature::OverlayPlace, &found)[0].0, POSITION);
        }
    }
    // Off, or only in games (the bar hides under a game): nothing.
    let mut off = overlay_at(bar_at(Edge::Bottom), Place::Bottom);
    off.overlay = false;
    assert!(found(&off).is_empty());
    let mut no_bar = overlay_at(bar_at(Edge::Bottom), Place::Bottom);
    no_bar.bar = false;
    assert!(found(&no_bar).is_empty());
}

#[test]
fn the_overlay_on_the_panels_side_warns_and_only_on_its_screen() {
    let panel = |side| Now {
        panel: true,
        panel_side: Some(side),
        main_from_left: 2,
        ..Now::default()
    };
    let right = overlay_at(panel(Edge::Right), Place::TopRight);
    assert!(joined(&found(&right), OVERLAY, PANEL));
    let left = overlay_at(panel(Edge::Left), Place::TopRight);
    assert!(!joined(&found(&left), OVERLAY, PANEL));
    // On another screen than the main one: apart; on the main one named
    // by its number from the left: together.
    let other = Now {
        overlay_screen: 1,
        ..right.clone()
    };
    assert!(!joined(&found(&other), OVERLAY, PANEL));
    let main = Now {
        overlay_screen: 2,
        ..right
    };
    assert!(joined(&found(&main), OVERLAY, PANEL));
}

#[test]
fn the_clock_over_windows_taskbar_counts_only_while_the_bar_is_off() {
    let clock = Party::Feature(Feature::FreeClock);
    let now = Now {
        free_clock: true,
        tray: Some((Edge::Bottom, Part::End)),
        ..overlay_at(Now::default(), Place::BottomRight)
    };
    assert!(joined(&found(&now), OVERLAY, clock));
    let left = Now {
        overlay_place: Place::BottomLeft,
        ..now.clone()
    };
    assert!(!joined(&found(&left), OVERLAY, clock));
    let with_bar = Now {
        bar: true,
        bar_edge: Some(Edge::Top),
        ..now
    };
    assert!(!joined(&found(&with_bar), OVERLAY, clock));
}

#[test]
fn two_actions_on_the_same_keys_are_blocked_and_the_panic_key_is_kept() {
    let alt_e = Shortcut::new(Mods::ALT, 0x45);
    let now = Now {
        shortcuts: vec![(Action::Overlay, alt_e), (Action::Island, alt_e)],
        ..Now::default()
    };
    let found = found(&now);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].effect, Effect::Blocked);
    assert!(joined(
        &found,
        Party::Feature(Feature::Shortcut(Action::Overlay)),
        Party::Feature(Feature::Shortcut(Action::Island))
    ));
    let panic = Now {
        shortcuts: vec![(Action::Widgets, PANIC)],
        ..Now::default()
    };
    let mine = about(Feature::Shortcut(Action::Widgets), &super::found(&panic));
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].0, Party::Panic);
    assert_eq!(mine[0].1.effect, Effect::Blocked);
    // The defaults take no two the same, nor the panic key.
    let defaults = crate::shortcut::Shortcuts::default();
    let now = Now {
        shortcuts: ALL_ACTIONS
            .into_iter()
            .filter_map(|a| defaults.get(a).map(|c| (a, c)))
            .collect(),
        ..Now::default()
    };
    assert!(super::found(&now).is_empty());
}

#[test]
fn a_rival_counts_only_while_the_option_it_fights_is_on() {
    // 0.1.0's: a program running is named only while the same feature is on.
    let running = vec!["translucenttb.exe".to_string(), "flux.exe".to_string()];
    let off = Now {
        running: running.clone(),
        ..Now::default()
    };
    assert!(found(&off).is_empty());
    let on = Now {
        bar: true,
        running,
        ..Now::default()
    };
    let mine = about(Feature::Bar, &found(&on));
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].0.name(), "TranslucentTB");
    // Windhawk is against both the bar and Explorer styling, each its own.
    let both = Now {
        bar: true,
        explorer_styling: true,
        running: vec!["windhawk.exe".to_string()],
        ..Now::default()
    };
    let found = found(&both);
    assert_eq!(about(Feature::Bar, &found).len(), 1);
    assert_eq!(about(Feature::ExplorerStyling, &found).len(), 1);
}

#[test]
fn the_programs_looked_for_are_the_tables_and_lower_case() {
    let programs = programs();
    assert_eq!(programs.len(), 6, "{programs:?}");
    for exe in programs {
        assert_eq!(exe, exe.to_lowercase());
        assert!(exe.ends_with(".exe"));
    }
}

/// Both change Windows' auto-hide: the taskbar hidden for full windows
/// waits while the bar has its place, and nothing is said with one off.
#[test]
fn the_bar_overrides_the_taskbar_hidden_for_full_windows() {
    let bar = bar_at(Edge::Bottom);
    let both = Now {
        taskbar_for_full: true,
        ..bar.clone()
    };
    let found = found(&both);
    let mine = about(Feature::TaskbarForFull, &found);
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].0, Party::Feature(Feature::Bar));
    assert_eq!(mine[0].1.effect, Effect::Overrides);
    // It can still be chosen with the bar on.
    assert!(blocked_if_on(&bar, Feature::TaskbarForFull).is_none());
}

#[test]
fn a_switch_a_rule_blocks_is_greyed_only_while_it_is_off() {
    fn on_together(seen: &Seen, _: Party, _: Party) -> bool {
        seen.now.bar && seen.now.panel
    }
    let rules = [Rule {
        a: feature(Feature::Bar),
        b: feature(Feature::WidgetsPanel),
        effect: Effect::Blocked,
        says: "test",
        holds: on_together,
    }];
    let bar = bar_at(Edge::Bottom);
    let (other, f) = blocked_if_on_in(&rules, &bar, Feature::WidgetsPanel).expect("blocked");
    assert_eq!(other, Party::Feature(Feature::Bar));
    assert_eq!(f.effect, Effect::Blocked);
    let both = Now {
        panel: true,
        ..bar.clone()
    };
    assert!(blocked_if_on_in(&rules, &both, Feature::WidgetsPanel).is_none());
    assert!(blocked_if_on_in(&rules, &Now::default(), Feature::WidgetsPanel).is_none());
    // Not a switch.
    assert!(blocked_if_on_in(&rules, &bar, Feature::BarPosition).is_none());
}

#[test]
fn claims_are_the_same_as_windows_compares_them() {
    let reg = |key: &str, name: &str| {
        Claim::Target(Target::Registry {
            hive: crate::ledger::Hive::User,
            key: key.to_owned(),
            name: name.to_owned(),
        })
    };
    assert!(same(
        &reg(r"Software\Microsoft", "TaskbarDa"),
        &reg(r"SOFTWARE\microsoft", "taskbarda")
    ));
    assert!(!same(
        &reg(r"Software\Microsoft", "TaskbarDa"),
        &reg(r"Software\Microsoft", "TaskbarMn")
    ));
    let area = |screen, edge, part| Area {
        screen,
        edge,
        part,
        room: Room::Screen,
    };
    assert!(meet(
        area(Screen::All, Edge::Top, Part::Whole),
        area(Screen::Nth(3), Edge::Top, Part::Start)
    ));
    assert!(!meet(
        area(Screen::Main, Edge::Top, Part::End),
        area(Screen::Main, Edge::Top, Part::Start)
    ));
    assert!(!meet(
        area(Screen::Main, Edge::Top, Part::Whole),
        area(Screen::Nth(2), Edge::Top, Part::Whole)
    ));
    // The work area lies inside the strips kept out of it: what is in it
    // never meets them; what is over the whole screen meets both.
    let strip = Area {
        room: Room::Strip,
        ..area(Screen::All, Edge::Left, Part::Whole)
    };
    let work = Area {
        room: Room::WorkArea,
        ..area(Screen::Main, Edge::Left, Part::Whole)
    };
    let screen = area(Screen::Main, Edge::Left, Part::Middle);
    assert!(!meet(strip, work) && !meet(work, strip));
    assert!(meet(screen, strip) && meet(screen, work));
}

#[test]
fn every_name_and_sentence_is_a_line_of_its_own() {
    let mut parties: Vec<Party> = Vec::new();
    for r in RULES {
        assert!(r.says.ends_with('.'), "{}", r.says);
        assert!(r.says.len() <= 140, "{}", r.says);
        parties.extend(r.a.parties());
        parties.extend(r.b.parties());
    }
    for p in parties {
        assert!(!p.name().is_empty() && !p.name().contains('\n'));
    }
}

fn any_now() -> impl Strategy<Value = Now> {
    let tweaks: Vec<&'static str> = crate::tweaks::catalog::all()
        .into_iter()
        .map(|t| t.id)
        .collect();
    let edge = prop::sample::select(vec![Edge::Top, Edge::Bottom, Edge::Left, Edge::Right]);
    let part = prop::sample::select(vec![Part::Start, Part::Middle, Part::End]);
    // Few chords, so that two actions often share one.
    let chord = prop::sample::select(vec![
        Shortcut::new(Mods::ALT, 0x45),
        Shortcut::new(Mods::ALT, 0x57),
        Shortcut::new(Mods::CTRL_ALT, 0x4D),
        PANIC,
    ]);
    let shortcuts = prop::collection::vec((0..ALL_ACTIONS.len(), chord), 0..6).prop_map(|v| {
        let mut out: Vec<(Action, Shortcut)> = Vec::new();
        for (i, c) in v {
            let a = ALL_ACTIONS[i];
            if !out.iter().any(|(b, _)| *b == a) {
                out.push((a, c));
            }
        }
        out
    });
    let running = prop::sample::subsequence(programs(), 0..=6)
        .prop_map(|v| v.into_iter().map(str::to_owned).collect::<Vec<_>>());
    (
        (any::<bool>(), prop::option::of(edge.clone())),
        (
            any::<bool>(),
            prop::sample::select(PLACES.to_vec()),
            0u8..4,
            0u8..4,
        ),
        (any::<bool>(), prop::option::of((edge.clone(), part))),
        (any::<bool>(), prop::option::of(edge), any::<bool>()),
        (any::<bool>(), any::<bool>()),
        shortcuts,
        prop::sample::subsequence(tweaks.clone(), 0..=tweaks.len()),
        running,
    )
        .prop_map(
            |(
                (bar, bar_edge),
                (overlay, overlay_place, overlay_screen, main_from_left),
                (free_clock, tray),
                (panel, panel_side, explorer_styling),
                (taskbar_for_full, see_through),
                shortcuts,
                tweaks,
                running,
            )| Now {
                bar,
                bar_edge,
                overlay,
                overlay_place,
                overlay_screen,
                main_from_left,
                free_clock,
                tray,
                panel,
                panel_side,
                explorer_styling,
                taskbar_for_full,
                see_through,
                shortcuts,
                tweaks,
                running,
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// `07` P0, `08`: whenever two parties hold the same thing (a ledger
    /// target, keys, part of a screen's edge, a window style, an audio
    /// endpoint), a rule joins them.
    #[test]
    fn every_two_options_holding_the_same_thing_have_a_rule(now in any_now()) {
        let claims = claims(&now);
        let found = found(&now);
        for (i, (pa, ca)) in claims.iter().enumerate() {
            for (pb, cb) in &claims[i + 1..] {
                if pa != pb && same(ca, cb) {
                    prop_assert!(
                        joined(&found, *pa, *pb),
                        "{pa:?} and {pb:?} both hold {ca:?}, and no rule joins them"
                    );
                }
            }
        }
    }

    /// A rule holds only between parties that are there: no warning
    /// about an option that is off.
    #[test]
    fn a_rule_names_only_what_holds(now in any_now()) {
        for f in found(&now) {
            for p in [f.a, f.b] {
                let there = match p {
                    Party::Feature(Feature::Bar) => now.bar,
                    Party::Feature(Feature::BarPosition) => now.bar,
                    Party::Feature(Feature::OverlayPlace) => now.overlay,
                    Party::Feature(Feature::FreeClock) => now.free_clock && !now.bar,
                    Party::Feature(Feature::WidgetsPanel) => now.panel,
                    Party::Feature(Feature::ExplorerStyling) => now.explorer_styling,
                    Party::Feature(Feature::TaskbarForFull) => now.taskbar_for_full,
                    Party::Feature(Feature::SeeThrough) => now.see_through,
                    Party::Feature(Feature::Shortcut(a)) => now.keys(a).is_some(),
                    Party::Feature(Feature::Tweak(id)) => now.tweaks.contains(&id),
                    Party::Panic => true,
                    Party::Program { exe, .. } => now.running(exe),
                };
                prop_assert!(there, "{f:?}");
            }
        }
    }
}
