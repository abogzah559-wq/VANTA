//! The one shape every problem VANTA reports takes: what went wrong, how
//! serious it is, and the buttons that help. Status, Settings and the
//! updater all show it the same way (`ui_kit::notice`).

use serde::{Deserialize, Serialize};

/// Something the user should know about and may be able to fix.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    /// Stable ("notifications_off"), to tell problems apart.
    pub id: String,
    pub severity: Severity,
    /// Short, in sentence case.
    pub title: String,
    /// What happened, what still works, what to do.
    pub message: String,
    #[serde(default)]
    pub actions: Vec<ProblemAction>,
    /// The technical detail for a bug report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Error,
    /// Also what an unknown severity reads as (`serde(other)` has to be the
    /// last variant).
    #[default]
    #[serde(other)]
    Attention,
}

/// A button on a problem.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProblemAction {
    pub kind: ProblemActionKind,
    pub label: String,
    /// The URL for `OpenUrl`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemActionKind {
    OpenUrl,
    CollectDiagnostics,
    /// Try the failed thing again (the window that shows the problem handles
    /// it: an update check, a save).
    Retry,
    /// Open the debug log (Status).
    OpenLog,
    /// Open Windows' notification settings.
    OpenNotificationSettings,
    /// Open the Shortcuts page.
    OpenShortcutSettings,
    /// A kind this version doesn't know: not shown.
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_severity_and_action_still_parse() {
        let problem: Problem = serde_json::from_str(
            r#"{"id":"x","severity":"catastrophic","title":"T","message":"M",
                "actions":[{"kind":"reboot","label":"Reboot"}]}"#,
        )
        .unwrap();
        assert_eq!(problem.severity, Severity::Attention);
        assert_eq!(problem.actions[0].kind, ProblemActionKind::Unknown);
        assert_eq!(problem.detail, None);
    }
}
