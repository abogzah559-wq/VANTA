use super::*;
use proptest::prelude::*;

fn reg(name: &str) -> Target {
    Target::Registry {
        hive: Hive::User,
        key: r"Software\Test".into(),
        name: name.into(),
    }
}

fn apply(source: &str, changes: &[(&Target, Value)]) -> Edit {
    Edit::Apply {
        source: source.into(),
        changes: changes
            .iter()
            .map(|(t, v)| Change {
                target: (*t).clone(),
                value: v.clone(),
            })
            .collect(),
    }
}

fn undo(source: &str) -> Edit {
    Edit::Undo {
        source: source.into(),
    }
}

/// Every target's chain starts at what `initial` had, each link where the
/// one before ended, and the last ends at what the system holds.
fn chains_hold(ledger: &Ledger, sys: &Memory, initial: &Memory) -> Result<(), String> {
    for (target, chain) in ledger.chains() {
        if chain[0].before != initial.get(target) {
            return Err(format!("{target}: starts at {:?}", chain[0].before));
        }
        for w in chain.windows(2) {
            if w[1].before != w[0].after {
                return Err(format!("{target}: a link does not join"));
            }
        }
        if chain.last().map(|e| &e.after) != Some(&sys.get(target)) {
            return Err(format!("{target}: ends elsewhere"));
        }
    }
    Ok(())
}

#[test]
fn an_apply_is_recorded_with_what_was_there() {
    let (a, b) = (reg("a"), reg("b"));
    let mut sys = Memory::default();
    sys.state.insert(a.clone(), Value::dword(1));
    let mut ledger = Ledger::in_memory();
    ledger
        .apply(
            &mut sys,
            "s",
            vec![
                Change {
                    target: a.clone(),
                    value: Value::dword(2),
                },
                Change {
                    target: b.clone(),
                    value: Value::sz("x"),
                },
            ],
        )
        .unwrap();
    assert_eq!(sys.steps, 1, "one step");
    let e = ledger.entries();
    assert_eq!(e.len(), 2);
    assert_eq!(
        (e[0].before.clone(), e[0].after.clone()),
        (Value::dword(1), Value::dword(2))
    );
    assert_eq!(
        (e[1].before.clone(), e[1].after.clone()),
        (Value::Missing, Value::sz("x"))
    );
    assert_eq!(ledger.sources(), ["s"]);
    // The same source again keeps the first "before"; back to it, nothing
    // is left to undo.
    ledger.edit(&mut sys, &[apply("s", &[(&a, Value::dword(3))])]);
    assert_eq!(ledger.entries()[0].before, Value::dword(1));
    assert_eq!(ledger.entries()[0].after, Value::dword(3));
    ledger.edit(&mut sys, &[apply("s", &[(&a, Value::dword(1))])]);
    assert_eq!(ledger.entries().len(), 1);
    // What Windows holds already is not a change.
    ledger.edit(&mut sys, &[apply("t", &[(&a, Value::dword(1))])]);
    assert!(!ledger.has("t"));
    assert!(ledger.undo(&mut sys, "s").is_ok());
    assert_eq!(sys.get(&b), Value::Missing);
    assert!(ledger.entries().is_empty());
}

#[test]
fn a_refused_change_puts_its_edit_back_and_is_reported() {
    let (a, b) = (reg("a"), reg("b"));
    let mut sys = Memory {
        refused: vec![b.clone()],
        ..Memory::default()
    };
    sys.state.insert(a.clone(), Value::dword(1));
    let mut ledger = Ledger::in_memory();
    let failures = ledger.edit(
        &mut sys,
        &[
            apply("bad", &[(&a, Value::dword(2)), (&b, Value::dword(2))]),
            apply("good", &[(&reg("c"), Value::dword(5))]),
        ],
    );
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].source, "bad");
    assert!(failures[0].why.contains("refused"), "{}", failures[0].why);
    assert_eq!(sys.get(&a), Value::dword(1), "put back");
    assert!(!ledger.has("bad"));
    assert!(ledger.has("good"));
}

#[test]
fn a_change_that_does_not_read_back_is_put_back() {
    let a = reg("a");
    let mut sys = Memory {
        lost: vec![a.clone()],
        ..Memory::default()
    };
    sys.state.insert(a.clone(), Value::dword(7));
    let mut ledger = Ledger::in_memory();
    let failed = ledger
        .apply(
            &mut sys,
            "s",
            vec![Change {
                target: a.clone(),
                value: Value::Path { path: "p".into() },
            }],
        )
        .unwrap_err();
    assert!(failed.why.contains("reads back"), "{}", failed.why);
    assert_eq!(sys.get(&a), Value::dword(7));
    assert!(ledger.entries().is_empty());
}

#[test]
fn a_source_twice_in_one_step_is_refused() {
    let a = reg("a");
    let mut sys = Memory::default();
    let mut ledger = Ledger::in_memory();
    let failures = ledger.edit(&mut sys, &[apply("s", &[(&a, Value::dword(1))]), undo("s")]);
    assert_eq!(failures.len(), 1);
    assert_eq!(ledger.entries().len(), 1);
    assert!(ledger.undo(&mut sys, "s").is_ok());
    assert_eq!(sys.get(&a), Value::Missing);
}

#[test]
fn a_target_twice_in_one_step_is_refused() {
    let a = reg("a");
    let mut sys = Memory::default();
    let mut ledger = Ledger::in_memory();
    let failures = ledger.edit(
        &mut sys,
        &[
            apply("s", &[(&a, Value::dword(1))]),
            apply("t", &[(&a, Value::dword(2))]),
        ],
    );
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].source, "t");
    assert_eq!(sys.get(&a), Value::dword(1));
}

#[test]
fn undoing_a_source_under_another_rejoins_the_chain() {
    let a = reg("a");
    let mut sys = Memory::default();
    sys.state.insert(a.clone(), Value::dword(0));
    let initial = sys.clone();
    let mut ledger = Ledger::in_memory();
    for (s, v) in [("one", 1), ("two", 2), ("three", 3)] {
        ledger.edit(&mut sys, &[apply(s, &[(&a, Value::dword(v))])]);
    }
    let steps = sys.steps;
    ledger.undo(&mut sys, "two").unwrap();
    assert_eq!(sys.steps, steps, "not the end: nothing written");
    assert_eq!(sys.get(&a), Value::dword(3));
    chains_hold(&ledger, &sys, &initial).unwrap();
    ledger.undo(&mut sys, "three").unwrap();
    assert_eq!(sys.get(&a), Value::dword(1), "where one ends");
    chains_hold(&ledger, &sys, &initial).unwrap();
    assert!(ledger.undo_all(&mut sys).is_empty());
    assert_eq!(sys.get(&a), Value::dword(0));
}

/// Two options asking for the same of one setting (Windows' taskbar hidden
/// for the VANTA bar, and for a window that fills its screen): the first
/// undone leaves it as the other still asks, whichever came first.
#[test]
fn a_source_undone_leaves_what_another_asked_for_too() {
    let a = reg("a");
    for first in ["one", "two"] {
        let second = if first == "one" { "two" } else { "one" };
        let mut sys = Memory::default();
        sys.state.insert(a.clone(), Value::dword(0));
        let initial = sys.clone();
        let mut ledger = Ledger::in_memory();
        // The second asks twice, as the bar does when Explorer starts again.
        for s in [first, second, second] {
            ledger.edit(&mut sys, &[apply(s, &[(&a, Value::dword(1))])]);
        }
        assert!(ledger.has(second));
        ledger.undo(&mut sys, first).unwrap();
        assert_eq!(sys.get(&a), Value::dword(1), "{second} still asks for it");
        chains_hold(&ledger, &sys, &initial).unwrap();
        ledger.undo(&mut sys, second).unwrap();
        assert_eq!(sys.get(&a), Value::dword(0));
        assert!(ledger.entries().is_empty());
    }
}

#[test]
fn the_ledger_is_saved_and_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let a = reg("a");
    let mut sys = Memory::default();
    let mut ledger = Ledger::open(dir.path(), &sys).unwrap();
    assert!(dir.path().join(FILE).exists(), "saved when made");
    ledger
        .apply(
            &mut sys,
            "s",
            vec![Change {
                target: a,
                value: Value::dword(9),
            }],
        )
        .unwrap();
    let again = Ledger::open(dir.path(), &sys).unwrap();
    assert_eq!(again.entries(), ledger.entries());
    // A newer file, or one that cannot be read, is an error and stays.
    let newer = r#"{"version": 2, "entries": []}"#;
    std::fs::write(dir.path().join(FILE), newer).unwrap();
    assert!(Ledger::open(dir.path(), &sys).is_err());
    std::fs::write(dir.path().join(FILE), "{").unwrap();
    assert!(Ledger::open(dir.path(), &sys).is_err());
    assert_eq!(std::fs::read_to_string(dir.path().join(FILE)).unwrap(), "{");
}

/// Windows, as it is on the days it does not do what it is asked.
#[derive(Default)]
struct Moody {
    holds: Memory,
    /// Where the ledger is, looked at when Windows is about to change.
    dir: Option<std::path::PathBuf>,
    written_before: Vec<Entry>,
    /// Takes the first of this step's changes, and nothing after it.
    stops: bool,
}

impl System for Moody {
    fn read(&self, target: &Target) -> Result<Value, String> {
        self.holds.read(target)
    }

    fn write(&mut self, changes: &[Change]) -> Vec<Option<String>> {
        if let Some(dir) = &self.dir {
            let there = Ledger::open(dir, &self.holds).unwrap();
            self.written_before = there.entries().to_vec();
        }
        let takes = if self.stops && self.holds.steps > 0 {
            0
        } else if self.stops {
            1
        } else {
            changes.len()
        };
        let mut said = self.holds.write(&changes[..takes]);
        said.resize(changes.len(), Some("not now".to_owned()));
        said
    }
}

/// The power goes, or VANTA is ended, while Windows is being changed: what
/// was there is in the file already.
#[test]
fn what_was_there_is_written_down_before_windows_is_changed() {
    let dir = tempfile::tempdir().unwrap();
    let a = reg("a");
    let mut sys = Moody::default();
    sys.holds.state.insert(a.clone(), Value::dword(1));
    let mut ledger = Ledger::open(dir.path(), &sys).unwrap();
    sys.dir = Some(dir.path().to_owned());
    let first = ledger.edit(&mut sys, &[apply("s", &[(&a, Value::dword(2))])]);
    assert!(first.is_empty());
    let [e] = &sys.written_before[..] else {
        panic!("{:?}", sys.written_before);
    };
    assert_eq!((&e.before, &e.after), (&Value::dword(1), &Value::dword(2)));
    // The same source again: what was there at first is not lost for it.
    let second = ledger.edit(&mut sys, &[apply("s", &[(&a, Value::dword(3))])]);
    assert!(second.is_empty());
    let e = &sys.written_before[0];
    assert_eq!((&e.before, &e.after), (&Value::dword(1), &Value::dword(3)));
    // Taking it back: known until it is done.
    assert!(ledger.edit(&mut sys, &[undo("s")]).is_empty());
    assert_eq!(sys.written_before.len(), 1);
    assert_eq!(sys.holds.get(&a), Value::dword(1));
    assert!(Ledger::open(dir.path(), &sys).unwrap().entries().is_empty());
}

#[test]
fn nothing_is_changed_that_cannot_be_written_down() {
    let dir = tempfile::tempdir().unwrap();
    let there = dir.path().join("there");
    std::fs::create_dir(&there).unwrap();
    let a = reg("a");
    let mut sys = Memory::default();
    let mut ledger = Ledger::open(&there, &sys).unwrap();
    // A file in its place: the folder cannot be made again either.
    std::fs::remove_dir_all(&there).unwrap();
    std::fs::write(&there, b"").unwrap();
    let failed = ledger.edit(&mut sys, &[apply("s", &[(&a, Value::dword(2))])]);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].source, "s");
    assert_eq!((sys.steps, sys.get(&a)), (0, Value::Missing));
    assert!(ledger.entries().is_empty());
}

#[test]
fn what_could_not_be_put_back_can_be_later() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (reg("a"), reg("b"));
    let mut sys = Moody::default();
    sys.holds.state.insert(a.clone(), Value::dword(1));
    let mut ledger = Ledger::open(dir.path(), &sys).unwrap();
    sys.stops = true;
    let edit = apply("s", &[(&a, Value::dword(2)), (&b, Value::dword(2))]);
    let failed = ledger.edit(&mut sys, &[edit]);
    assert_eq!(failed.len(), 2, "{failed:?}");
    assert_eq!(sys.holds.get(&a), Value::dword(2));
    let mut ledger = Ledger::open(dir.path(), &sys).unwrap();
    assert_eq!(ledger.entries().len(), 1);
    sys.stops = false;
    assert!(ledger.edit(&mut sys, &[undo("s")]).is_empty());
    assert_eq!(sys.holds.get(&a), Value::dword(1));
    assert_eq!(sys.holds.get(&b), Value::Missing);
}

/// A shortcut deleted, a service gone with its program: the source's other
/// places still go back, and nothing is left to undo.
#[test]
fn what_is_not_there_any_more_does_not_hold_the_rest_back() {
    let (a, b) = (reg("a"), reg("b"));
    for all in [false, true] {
        let mut sys = Memory::default();
        sys.state.insert(a.clone(), Value::dword(1));
        sys.state.insert(b.clone(), Value::dword(1));
        let mut ledger = Ledger::in_memory();
        let edit = apply("s", &[(&a, Value::dword(2)), (&b, Value::dword(2))]);
        assert!(ledger.edit(&mut sys, &[edit]).is_empty());
        sys.deleted = vec![a.clone()];
        let failed = if all {
            ledger.undo_all(&mut sys)
        } else {
            ledger.edit(&mut sys, &[undo("s")])
        };
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(sys.get(&b), Value::dword(1));
        assert!(ledger.entries().is_empty());
        // A change of what is not there is still refused.
        let edit = apply("s", &[(&a, Value::dword(2))]);
        assert_eq!(ledger.edit(&mut sys, &[edit]).len(), 1);
    }
}

fn desktop(pictures: &[(&str, &str)]) -> Value {
    Value::Desktop {
        pictures: pictures
            .iter()
            .map(|(id, p)| ((*id).to_owned(), (*p).to_owned()))
            .collect(),
        fit: 4,
        slideshow: None,
        spotlight: false,
    }
}

#[test]
fn a_desktop_is_as_asked_whatever_screens_came_and_went() {
    let asked = desktop(&[("one", "a.jpg"), ("two", "b.jpg")]);
    for (now, is) in [
        (desktop(&[("one", "a.jpg"), ("two", "b.jpg")]), true),
        (desktop(&[("two", "b.jpg"), ("one", "a.jpg")]), true),
        (desktop(&[("two", "b.jpg")]), true),
        (desktop(&[("two", "b.jpg"), ("three", "a.jpg")]), true),
        (desktop(&[("two", "a.jpg")]), false),
        (desktop(&[("two", "b.jpg"), ("three", "v.jpg")]), false),
        (desktop(&[]), false),
        (Value::Missing, false),
    ] {
        assert_eq!(now.is(&asked), is, "{now:?}");
    }
    assert!(desktop(&[]).is(&desktop(&[])));
    assert!(!asked.is(&desktop(&[])));
    let Value::Desktop { pictures, .. } = asked.clone() else {
        unreachable!()
    };
    let other = Value::Desktop {
        pictures,
        fit: 2,
        slideshow: None,
        spotlight: false,
    };
    assert!(!other.is(&asked));
}

/// VANTA's background, and then one the person chose in Windows: undoing
/// VANTA's leaves theirs. One screen more is not their choice.
#[test]
fn a_background_chosen_since_is_left() {
    let before = desktop(&[("one", "own.jpg")]);
    for (now, after) in [
        (
            desktop(&[("one", "new.jpg")]),
            desktop(&[("one", "new.jpg")]),
        ),
        (desktop(&[("one", "")]), desktop(&[("one", "")])),
        (
            desktop(&[("one", "v.jpg"), ("two", "w.jpg")]),
            before.clone(),
        ),
        (desktop(&[("one", "v.jpg")]), before.clone()),
    ] {
        for all in [false, true] {
            let mut sys = Memory::default();
            sys.state.insert(Target::Desktop, before.clone());
            let mut ledger = Ledger::in_memory();
            let edit = apply("s", &[(&Target::Desktop, desktop(&[("one", "v.jpg")]))]);
            assert!(ledger.edit(&mut sys, &[edit]).is_empty());
            sys.state.insert(Target::Desktop, now.clone());
            let failed = if all {
                ledger.undo_all(&mut sys)
            } else {
                ledger.edit(&mut sys, &[undo("s")])
            };
            assert!(failed.is_empty(), "{failed:?}");
            assert_eq!(sys.get(&Target::Desktop), after);
            assert!(ledger.entries().is_empty());
        }
    }
}

#[test]
fn the_file_reads_as_it_is_written() {
    let entry = Entry {
        source: "tweak:x".into(),
        target: Target::Service {
            name: "SysMain".into(),
        },
        before: Value::Start {
            code: 2,
            delayed: false,
        },
        after: Value::Start {
            code: 4,
            delayed: false,
        },
        at: 1,
    };
    let text = serde_json::to_string(&entry).unwrap();
    assert_eq!(
        text,
        r#"{"source":"tweak:x","target":{"type":"service","name":"SysMain"},"before":{"type":"start","code":2,"delayed":false},"after":{"type":"start","code":4,"delayed":false},"at":1}"#
    );
    assert_eq!(serde_json::from_str::<Entry>(&text).unwrap(), entry);
    assert_eq!(Value::dword(1).as_dword(), Some(1));
    assert_eq!(
        Value::sz("a"),
        Value::Registry {
            kind: 1,
            bytes: vec![97, 0, 0, 0]
        }
    );
}

/// A shortcut of every user's needs rights, as 0.1.0 changed it with them;
/// the user's own, one that climbs out of a shared folder, and the user's
/// other places do not.
#[test]
fn only_shared_shortcuts_and_the_machine_need_rights() {
    let public = std::env::var("PUBLIC").expect("Windows sets PUBLIC");
    let data = std::env::var("ProgramData").expect("Windows sets ProgramData");
    let icon = |path: String| Target::ShortcutIcon { path: path.into() };
    let shared = [
        format!(r"{public}\Desktop\Steam.lnk"),
        format!(r"{}\Desktop\Steam.lnk", public.to_lowercase()),
        format!(r"{data}\Microsoft\Windows\Start Menu\Programs\Steam.lnk"),
    ];
    for path in shared {
        assert!(icon(path.clone()).needs_rights(), "{path}");
    }
    let profile = std::env::var("USERPROFILE").expect("Windows sets USERPROFILE");
    let own = [
        format!(r"{profile}\Desktop\Steam.lnk"),
        format!(r"{public}\..\{}\Desktop\Steam.lnk", "Someone"),
        format!(r"{public}x\Desktop\Steam.lnk"),
        r"Desktop\Steam.lnk".to_owned(),
    ];
    for path in own {
        assert!(!icon(path.clone()).needs_rights(), "{path}");
    }
    let file = Target::File {
        path: format!(r"{public}\x.txt").into(),
    };
    assert!(!file.needs_rights(), "only a shortcut's icon");
    assert!(!Target::Wallpaper.needs_rights());
    assert!(!Target::TaskbarAutoHide.needs_rights());
    assert!(!Target::IconNames.needs_rights());
    assert!(!reg("x").needs_rights());
    let machine = Target::Registry {
        hive: Hive::Machine,
        key: "SOFTWARE".into(),
        name: "x".into(),
    };
    assert!(machine.needs_rights());
}

/// The targets the property test changes, and the values it writes.
fn targets() -> Vec<Target> {
    vec![
        reg("a"),
        Target::Registry {
            hive: Hive::Machine,
            key: "K".into(),
            name: "b".into(),
        },
        Target::Service { name: "s".into() },
        Target::TaskbarAutoHide,
        Target::IconNames,
        Target::ShortcutIcon {
            path: "x.lnk".into(),
        },
    ]
}

fn value() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Missing),
        (0u32..3).prop_map(Value::dword),
        any::<bool>().prop_map(|on| Value::Flag { on }),
    ]
}

/// Written only: a target in `lost` reads it back as nothing.
fn written() -> impl Strategy<Value = Value> {
    prop_oneof![
        4 => value(),
        1 => (0u8..2).prop_map(|p| Value::Path { path: format!("p{p}") }),
    ]
}

#[derive(Debug, Clone)]
enum Step {
    Apply(usize, Vec<(usize, Value)>),
    Undo(usize),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        3 => (0usize..4, prop::collection::vec((0usize..5, written()), 1..4))
            .prop_map(|(s, c)| Step::Apply(s, c)),
        1 => (0usize..4).prop_map(Step::Undo),
    ]
}

proptest! {
    /// `01` §7: for any sequence of applies (and undos, refused writes and
    /// changes that do not read back), `undo_all` returns every target to
    /// what it held before.
    #[test]
    fn undo_all_returns_the_state_from_before(
        initial in prop::collection::vec(value(), 5),
        refused in 0u32..32,
        lost in 0u32..32,
        steps in prop::collection::vec(prop::collection::vec(step(), 1..3), 1..16),
    ) {
        let all = targets();
        let mut sys = Memory::default();
        for (t, v) in all.iter().zip(&initial) {
            sys.state.insert(t.clone(), v.clone());
        }
        sys.refused = all.iter().enumerate().filter(|(i, _)| refused & (1 << i) != 0).map(|(_, t)| t.clone()).collect();
        sys.lost = all.iter().enumerate().filter(|(i, _)| lost & (1 << i) != 0).map(|(_, t)| t.clone()).collect();
        let before = sys.clone();
        let mut ledger = Ledger::in_memory();
        for group in steps {
            let edits: Vec<Edit> = group
                .into_iter()
                .map(|s| match s {
                    Step::Apply(source, changes) => Edit::Apply {
                        source: format!("s{source}"),
                        changes: changes
                            .into_iter()
                            .map(|(t, value)| Change { target: all[t].clone(), value })
                            .collect(),
                    },
                    Step::Undo(source) => Edit::Undo { source: format!("s{source}") },
                })
                .collect();
            let _ = ledger.edit(&mut sys, &edits);
            prop_assert!(chains_hold(&ledger, &sys, &before).is_ok(), "{:?}", chains_hold(&ledger, &sys, &before));
        }
        let mut writable = sys.clone();
        writable.refused.clear();
        let failures = ledger.undo_all(&mut writable);
        prop_assert!(failures.is_empty(), "{failures:?}");
        for t in &all {
            prop_assert_eq!(writable.get(t), before.get(t), "{}", t);
        }
        prop_assert!(ledger.entries().is_empty());
    }
}

/// Somebody else wrote a place since: let go of, it stays as they left it,
/// and the source's other places still go back.
#[test]
fn a_place_let_go_of_stays_as_it_is() {
    let (a, b) = (reg("a"), reg("b"));
    let mut sys = Memory::default();
    sys.state.insert(a.clone(), Value::dword(1));
    let mut ledger = Ledger::in_memory();
    let edits = [
        apply("s", &[(&a, Value::dword(2)), (&b, Value::dword(3))]),
        apply("other", &[(&b, Value::dword(4))]),
    ];
    for e in edits {
        assert!(ledger.edit(&mut sys, &[e]).is_empty());
    }
    sys.state.insert(a.clone(), Value::sz("theirs"));
    ledger.forget("s", &a);
    assert!(ledger.edit(&mut sys, &[undo("s")]).is_empty());
    assert_eq!(sys.get(&a), Value::sz("theirs"));
    assert_eq!(sys.get(&b), Value::dword(4), "the other source's stays");
    assert!(ledger.edit(&mut sys, &[undo("other")]).is_empty());
    assert_eq!(sys.get(&b), Value::Missing);
    assert!(ledger.entries().is_empty());
}
