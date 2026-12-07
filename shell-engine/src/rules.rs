//! The rules VANTA hands the engine, and how they are read.
//!
//! A rule is one line: `selector | Property=Value`. The selector is one or
//! more parts joined by ` > `: the last part is the element itself, each
//! earlier part one of its ancestors (in that order, any depth); joined by
//! ` >> ` instead, the earlier part is its very parent. A part is
//! `Type#Name[Property=Value]`, every piece optional; a type matches by its
//! full name or its last part(s) (`TaskListButton` matches
//! `Taskbar.TaskListButton`).

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    pub(crate) ty: String,
    pub(crate) name: String,
    pub(crate) filter: Option<(String, String)>,
    /// Written after ` >> `: the part before it is this one's very parent.
    pub(crate) direct: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rule {
    pub(crate) chain: Vec<Part>,
    pub(crate) prop: String,
    pub(crate) value: String,
    /// The rule as written, to name it when it matches nothing.
    pub(crate) line: String,
}

pub(crate) fn parse_part(s: &str) -> Option<Part> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (head, filter) = match s.find('[') {
        Some(i) if s.ends_with(']') => {
            let inner = &s[i + 1..s.len() - 1];
            let (k, v) = inner.split_once('=')?;
            (&s[..i], Some((k.trim().to_owned(), v.trim().to_owned())))
        }
        _ => (s, None),
    };
    let (ty, name) = match head.split_once('#') {
        Some((t, n)) => (t.trim(), n.trim()),
        None => (head.trim(), ""),
    };
    Some(Part {
        ty: ty.to_owned(),
        name: name.to_owned(),
        filter,
        direct: false,
    })
}

pub(crate) fn parse_rules(text: &str) -> Vec<Rule> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let Some((sel, set)) = line.rsplit_once('|') else {
            continue;
        };
        let Some((prop, value)) = set.split_once('=') else {
            continue;
        };
        let chain: Option<Vec<Part>> = sel
            .split(" > ")
            .flat_map(|piece| {
                piece
                    .split(" >> ")
                    .enumerate()
                    .map(|(i, part)| parse_part(part).map(|p| Part { direct: i > 0, ..p }))
            })
            .collect();
        let Some(chain) = chain.filter(|c| !c.is_empty()) else {
            continue;
        };
        out.push(Rule {
            chain,
            prop: prop.trim().to_owned(),
            value: value.trim().to_owned(),
            line: line.to_owned(),
        });
    }
    out
}

pub(crate) fn type_matches(full: &str, want: &str) -> bool {
    want.is_empty() || full == want || full.ends_with(&format!(".{want}"))
}

#[cfg(test)]
mod tests {
    use super::{parse_rules, type_matches};

    #[test]
    fn rules_are_read() {
        let r = parse_rules(
            "// a comment\n\
             Taskbar.TaskbarBackground > Rectangle#BackgroundFill | Fill=#80FF0000\n\
             ExperienceToggleButton#LaunchListButton[AutomationProperties.AutomationId=StartButton] | Visibility=Collapsed\n\
             nonsense\n",
        );
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].chain.len(), 2);
        assert_eq!(r[0].chain[1].name, "BackgroundFill");
        assert_eq!(r[0].value, "#80FF0000");
        assert_eq!(
            r[0].line,
            "Taskbar.TaskbarBackground > Rectangle#BackgroundFill | Fill=#80FF0000"
        );
        assert_eq!(
            r[1].chain[0].filter,
            Some((
                "AutomationProperties.AutomationId".into(),
                "StartButton".into()
            ))
        );
        let r = parse_rules("A > Grid#L1Grid >> Border | Background=#FF000000\n");
        let direct: Vec<bool> = r[0].chain.iter().map(|p| p.direct).collect();
        assert_eq!(direct, [false, false, true]);
        assert!(type_matches("Taskbar.TaskListButton", "TaskListButton"));
        assert!(!type_matches("Taskbar.TaskListButtonX", "TaskListButton"));
    }

    fn part() -> impl proptest::strategy::Strategy<Value = super::Part> {
        use proptest::prelude::*;
        (
            "([A-Z][A-Za-z0-9]{0,8}\\.){0,2}[A-Z][A-Za-z0-9]{0,10}",
            "([A-Z][A-Za-z0-9_]{0,10})?",
            proptest::option::of((
                "[A-Z][A-Za-z.]{0,14}",
                "[A-Za-z0-9#]([A-Za-z0-9 #,.]{0,10}[A-Za-z0-9#])?",
            )),
            any::<bool>(),
        )
            .prop_map(|(ty, name, filter, direct)| super::Part {
                ty,
                name,
                filter,
                direct,
            })
    }

    fn written(chain: &[super::Part], prop: &str, value: &str) -> String {
        let mut line = String::new();
        for (i, p) in chain.iter().enumerate() {
            if i > 0 {
                line.push_str(if p.direct { " >> " } else { " > " });
            }
            line.push_str(&p.ty);
            if !p.name.is_empty() {
                line.push('#');
                line.push_str(&p.name);
            }
            if let Some((k, v)) = &p.filter {
                line.push_str(&format!("[{k}={v}]"));
            }
        }
        format!("{line} | {prop}={value}")
    }

    proptest::proptest! {
        /// Whatever text reaches the engine (a file half written, another
        /// program's, nonsense), reading it never panics inside Explorer.
        #[test]
        fn reading_rules_never_panics(text in "\\PC{0,200}") {
            let _ = parse_rules(&text);
            let _ = super::parse_part(&text);
        }

        /// The same with the characters rules are made of, in any order.
        #[test]
        fn reading_rule_like_text_never_panics(text in "[A-Za-z#\\[\\]=|> .\\n/]{0,120}") {
            for rule in parse_rules(&text) {
                proptest::prop_assert!(!rule.chain.is_empty());
                proptest::prop_assert!(!rule.line.is_empty());
            }
        }

        /// A rule written out the way VANTA writes them is read back as
        /// the very same rule.
        #[test]
        fn a_written_rule_is_read_back_the_same(
            mut chain in proptest::collection::vec(part(), 1..5),
            prop in "[A-Z][A-Za-z.]{0,16}",
            value in "[A-Za-z0-9#]([A-Za-z0-9#,. ]{0,12}[A-Za-z0-9#])?",
        ) {
            // The first part has nothing before it to be the child of.
            chain[0].direct = false;
            let line = written(&chain, &prop, &value);
            let rules = parse_rules(&format!("// made by a test\n\n{line}\n"));
            proptest::prop_assert_eq!(rules.len(), 1, "{}", line);
            proptest::prop_assert_eq!(&rules[0].chain, &chain);
            proptest::prop_assert_eq!(&rules[0].prop, &prop);
            proptest::prop_assert_eq!(&rules[0].value, &value);
            proptest::prop_assert_eq!(&rules[0].line, &line);
        }

        /// A type matches by its full name or by its last parts, at a dot.
        #[test]
        fn a_type_matches_only_at_a_dot(
            owner in "([A-Z][a-z]{1,6}\\.){0,3}",
            name in "[A-Z][a-z]{1,8}",
            extra in "[a-z]{1,3}",
        ) {
            let full = format!("{owner}{name}");
            proptest::prop_assert!(type_matches(&full, &name));
            proptest::prop_assert!(type_matches(&full, &full));
            proptest::prop_assert!(type_matches(&full, ""));
            let longer = format!("{extra}{name}");
            proptest::prop_assert!(!type_matches(&full, &longer) || full == longer);
        }
    }
}
