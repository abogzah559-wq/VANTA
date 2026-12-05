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
}
