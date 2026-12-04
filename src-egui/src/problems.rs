//! Every problem the app itself reports, in one place and one wording.
//! Shown with `ui_kit::notice`; written for someone who has never seen the
//! code: what happened, what still works, what to do.

use tzt_core::control::{Problem, ProblemAction, ProblemActionKind, Severity};

pub const DOWNLOAD_URL: &str = "https://3zt.pages.dev/#download";

fn action(kind: ProblemActionKind, label: &str, target: Option<&str>) -> ProblemAction {
    ProblemAction {
        kind,
        label: label.to_owned(),
        target: target.map(str::to_owned),
    }
}

fn problem(
    id: &str,
    severity: Severity,
    title: &str,
    message: String,
    actions: Vec<ProblemAction>,
    detail: Option<String>,
) -> Problem {
    Problem {
        id: id.to_owned(),
        severity,
        title: title.to_owned(),
        message,
        actions,
        detail,
    }
}

/// An update check or download failed.
pub fn update_failed(error: &str) -> Problem {
    problem(
        "update_failed",
        Severity::Error,
        "Couldn't update",
        "VANTA couldn't check for or download the update. It tries again by itself; you can \
         also try again now, or download the latest version from 3zt.pages.dev."
            .to_owned(),
        // "Try Again" is the Updates window's own footer button.
        vec![action(
            ProblemActionKind::OpenUrl,
            "Download VANTA",
            Some(DOWNLOAD_URL),
        )],
        Some(error.to_owned()),
    )
}

/// Wallpaper Engine's last command failed.
pub fn wallpaper_engine_failed(error: &str) -> Problem {
    problem(
        "wallpaper_engine_failed",
        Severity::Attention,
        "Wallpaper Engine didn't do what was asked",
        "The last command to Wallpaper Engine failed. The details are in the log.".to_owned(),
        vec![action(ProblemActionKind::OpenLog, "Open log", None)],
        Some(error.to_owned()),
    )
}

/// Why Windows doesn't show VANTA's notifications (#449).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationsOff {
    /// Turned off for VANTA in Windows' notification settings.
    ForTztRig,
    /// Turned off for every app.
    ForAllApps,
    /// Turned off by the organisation's policy.
    ByPolicy,
}

/// Windows turned the notifications off: alerts won't show.
pub fn notifications_off(why: NotificationsOff) -> Problem {
    let open_settings = || {
        action(
            ProblemActionKind::OpenNotificationSettings,
            "Open Windows settings",
            None,
        )
    };
    let (message, actions) = match why {
        NotificationsOff::ForTztRig => (
            "Notifications from VANTA are turned off in Windows, so alerts won't show. \
             Everything else keeps working. Turn VANTA back on under Notifications in Windows \
             settings.",
            vec![open_settings()],
        ),
        NotificationsOff::ForAllApps => (
            "Notifications are turned off for all apps in Windows, so VANTA's alerts won't show \
             either. Everything else keeps working. Turn notifications back on in Windows settings.",
            vec![open_settings()],
        ),
        NotificationsOff::ByPolicy => (
            "Your organisation's policy turns notifications off on this PC, so VANTA's alerts \
             won't show. Everything else keeps working. Ask whoever manages this PC.",
            Vec::new(),
        ),
    };
    problem(
        "notifications_off",
        Severity::Attention,
        "Notifications are off in Windows",
        message.to_owned(),
        actions,
        None,
    )
}

/// The same problem as [`hotkeys_taken`], compact for its row in Settings →
/// Shortcuts, where the fix is the row's own control.
pub fn hotkey_taken_in_row(chords: &[String]) -> String {
    let (verb, reach) = if chords.len() == 1 {
        ("uses", "it doesn't")
    } else {
        ("use", "they don't")
    };
    format!(
        "Another program already {verb} {}, so {reach} reach VANTA. Choose a new shortcut \
         or turn it off.",
        chords.join(", ")
    )
}

/// Global shortcuts another program held when VANTA registered them
/// (#568): each chord with what it does. `None` when all registered. The
/// fix is in Settings → Shortcuts (#569).
pub fn hotkeys_taken(taken: &[(String, String)]) -> Option<Problem> {
    let (first, rest) = taken.split_first()?;
    let (title, list) = if rest.is_empty() {
        (
            "A shortcut is used by another program",
            format!("{} ({})", first.0, first.1),
        )
    } else {
        (
            "Shortcuts are used by another program",
            taken
                .iter()
                .map(|(chord, what)| format!("{chord} ({what})"))
                .collect::<Vec<_>>()
                .join(", "),
        )
    };
    Some(problem(
        "hotkeys_taken",
        Severity::Attention,
        title,
        format!(
            "Another program already uses {list}, so it doesn't reach VANTA. Everything else \
             keeps working. Choose another shortcut or turn it off in Settings → Shortcuts — or \
             change it in that program (NVIDIA App, for one, uses Ctrl+Alt+M for its own \
             microphone switch) and restart VANTA."
        ),
        vec![action(
            ProblemActionKind::OpenShortcutSettings,
            "Open Settings",
            None,
        )],
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_another_program_holds_is_named_with_what_it_does() {
        assert!(hotkeys_taken(&[]).is_none());
        let one = hotkeys_taken(&[("Ctrl+Alt+M".into(), "mute the microphone".into())]).unwrap();
        assert_eq!(one.title, "A shortcut is used by another program");
        assert!(one
            .message
            .starts_with("Another program already uses Ctrl+Alt+M (mute the microphone), "));
        let two = hotkeys_taken(&[
            ("Ctrl+Alt+M".into(), "mute the microphone".into()),
            ("Alt+F1".into(), "take a screenshot".into()),
        ])
        .unwrap();
        assert_eq!(two.title, "Shortcuts are used by another program");
        assert!(two
            .message
            .contains("Ctrl+Alt+M (mute the microphone), Alt+F1 (take a screenshot)"));
        // The fix is in Settings, one click away.
        assert!(two.message.contains("Settings → Shortcuts"));
        assert_eq!(
            two.actions.iter().map(|a| a.kind).collect::<Vec<_>>(),
            [ProblemActionKind::OpenShortcutSettings]
        );
    }

    #[test]
    fn every_problem_says_what_to_do_in_plain_words() {
        let all = [update_failed("m"), wallpaper_engine_failed("m")];
        for p in &all {
            assert!(!p.id.is_empty() && !p.title.is_empty(), "{p:?}");
            assert!(p.message.ends_with('.'), "a full sentence: {}", p.message);
            assert!(
                !p.title.ends_with('.'),
                "a title, not a sentence: {}",
                p.title
            );
            for a in &p.actions {
                if a.kind == ProblemActionKind::OpenUrl {
                    assert!(
                        a.target.as_deref().unwrap().starts_with("https://"),
                        "{a:?}"
                    );
                }
            }
        }
        let unique: std::collections::BTreeSet<_> = all.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(unique.len(), all.len(), "ids are unique");
    }

    #[test]
    fn notifications_off_offers_windows_settings_unless_a_policy_decides() {
        for why in [NotificationsOff::ForTztRig, NotificationsOff::ForAllApps] {
            let p = notifications_off(why);
            assert_eq!(p.severity, Severity::Attention);
            assert_eq!(
                p.actions.iter().map(|a| a.kind).collect::<Vec<_>>(),
                [ProblemActionKind::OpenNotificationSettings]
            );
        }
        assert!(notifications_off(NotificationsOff::ByPolicy)
            .actions
            .is_empty());
        // The source's line breaks mustn't leave runs of spaces in the text.
        for why in [
            NotificationsOff::ForTztRig,
            NotificationsOff::ForAllApps,
            NotificationsOff::ByPolicy,
        ] {
            assert!(!notifications_off(why).message.contains("  "), "{why:?}");
        }
    }
}
