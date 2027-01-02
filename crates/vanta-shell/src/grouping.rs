//! Which pin an open app's windows belong to, where its own id is not the
//! pin's: as Windows' taskbar does, by the identity Windows gives both
//! (AppUserModelID), and then by what its pin starts (an updater that opens
//! the program in a folder named by its version, a packaged app's program).

use crate::tracker::APPS_FOLDER;
use crate::{browser_profiles, jumplist, pins, tracker};

/// What is known of a pin besides its id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pin {
    /// As the bar names it ([`tracker::normalize_id`]).
    pub id: String,
    /// The identity Windows gives it (its shortcut's, or its program's).
    pub app: Option<String>,
    /// The program its launcher starts (`Update.exe --processStart X.exe`).
    pub starts: Option<String>,
}

/// Reads what is known of each pin: its shortcut's identity and what that
/// starts. Off the UI thread: the shortcuts are files.
///
/// Requires COM to be initialized on the calling thread.
#[must_use]
pub fn read(pins: &[String]) -> Vec<Pin> {
    let shortcuts = pins::shortcuts();
    pins.iter()
        .filter(|id| !browser_profiles::is_profile(id))
        .map(|id| {
            let link = shortcuts.iter().find(|link| link.target == *id);
            Pin {
                id: id.clone(),
                app: jumplist::identity(id, link.map(|link| link.path.clone())),
                starts: link.and_then(|link| started(&link.arguments)),
            }
        })
        .collect()
}

/// The program a launcher's arguments name: Squirrel's `--processStart
/// X.exe`, also written with `=`, in quotes, or as `--processStartAndWait`.
fn started(arguments: &str) -> Option<String> {
    let lower = arguments.to_lowercase();
    let at = lower.find("--processstart")? + "--processstart".len();
    let rest = lower[at..].strip_prefix("andwait").unwrap_or(&lower[at..]);
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    let name = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next(),
        None => rest.split_whitespace().next(),
    }?;
    let name = name.rsplit(['\\', '/']).next()?;
    tracker::is_program(name).then(|| name.to_owned())
}

/// The pin that the windows of the open app `id` belong to; `app` is the
/// identity Windows gives them. None when they have no pin, and for a
/// browser's profile, which is told apart from its browser on purpose
/// ([`browser_profiles`]).
#[must_use]
pub fn pin_of<'a>(id: &str, app: Option<&str>, pins: &'a [Pin]) -> Option<&'a str> {
    if browser_profiles::is_profile(id) {
        return None;
    }
    let app = app.or_else(|| id.strip_prefix(APPS_FOLDER));
    let same = |pin: &&Pin| pin.id.eq_ignore_ascii_case(id);
    let named = |pin: &&Pin| {
        let own = pin.app.as_deref();
        let own = own.or_else(|| pin.id.strip_prefix(APPS_FOLDER));
        own.zip(app).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    };
    let opened = |pin: &&Pin| opens(pin, id);
    let packaged = |pin: &&Pin| same_package(&pin.id, id);
    pins.iter()
        .find(same)
        .or_else(|| pins.iter().find(named))
        .or_else(|| pins.iter().find(opened))
        .or_else(|| pins.iter().find(packaged))
        .map(|pin| pin.id.as_str())
}

/// Whether the program `launcher` is the same app as `id`, which it opens
/// (both as [`tracker::normalize_id`] writes them).
pub(crate) fn starts(launcher: &str, id: &str) -> bool {
    let launcher = Pin {
        id: launcher.to_owned(),
        ..Pin::default()
    };
    opens(&launcher, id)
}

/// Whether the pin's program is what opens the program `id`.
fn opens(pin: &Pin, id: &str) -> bool {
    if !tracker::is_program(&pin.id) || !tracker::is_program(id) {
        return false;
    }
    let (Some((folder, launcher)), Some((_, name))) = (parts(&pin.id), parts(id)) else {
        return false;
    };
    // The same program of another version: `app-1.0.2\x.exe` beside
    // `app-1.0.1\x.exe`, or the `x.exe` above both that starts the newest.
    if unversioned(&pin.id) == unversioned(id) {
        return true;
    }
    let inside = id
        .strip_prefix(folder)
        .and_then(|rest| rest.strip_prefix('\\'));
    let Some(inside) = inside else {
        return false;
    };
    match (launcher, &pin.starts) {
        ("update.exe", Some(started)) => name == started,
        // Its shortcut is gone: what stands in its versions' folders.
        ("update.exe", None) => inside
            .split_once('\\')
            .is_some_and(|(version, file)| is_version(version) && !file.contains('\\')),
        // Steam's windows are drawn by a program of its own beside it.
        ("steam.exe", _) => name == "steamwebhelper.exe" && inside.starts_with(r"bin\"),
        _ => false,
    }
}

/// A path's folder and file name.
fn parts(path: &str) -> Option<(&str, &str)> {
    path.rsplit_once('\\')
}

/// Whether `folder` is one an updater (Squirrel) makes for a version:
/// `app-1.0.9175`.
fn is_version(folder: &str) -> bool {
    folder
        .strip_prefix("app-")
        .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
}

/// `path` without its version's folder.
fn unversioned(path: &str) -> String {
    let kept: Vec<&str> = path.split('\\').filter(|part| !is_version(part)).collect();
    kept.join("\\")
}

/// Whether one of the two is a packaged app's program and the other is the
/// same package's, by its program (of another version) or its identity.
/// Two identities of one package are two apps.
fn same_package(a: &str, b: &str) -> bool {
    if a.starts_with(APPS_FOLDER) && b.starts_with(APPS_FOLDER) {
        return false;
    }
    family(a).is_some_and(|family_a| family(b).as_ref() == Some(&family_a))
}

/// The package family of `id` (`name_publisher`, in lower case): of a
/// registered app, or of a program in the folder Windows keeps packages in,
/// named `name_version_architecture_resource_publisher`, or in that of their
/// aliases, named by the family.
fn family(id: &str) -> Option<String> {
    if let Some(aumid) = id.strip_prefix(APPS_FOLDER) {
        let (family, _) = aumid.split_once('!')?;
        return Some(family.to_lowercase());
    }
    let lower = id.to_lowercase();
    let (_, inside) = lower.split_once(r"\windowsapps\")?;
    let (package, _) = inside.split_once('\\')?;
    let names: Vec<&str> = package.split('_').collect();
    match names[..] {
        [name, publisher] | [name, _, _, _, publisher] => Some(format!("{name}_{publisher}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{pin_of, started, Pin, APPS_FOLDER};

    const LOCAL: &str = r"c:\users\x\appdata\local";

    fn pin(id: &str, app: Option<&str>, arguments: &str) -> Pin {
        Pin {
            id: id.to_owned(),
            app: app.map(str::to_owned),
            starts: started(arguments),
        }
    }

    /// Discord's three channels, each pinned by the shortcut its installer
    /// makes: Squirrel's updater with the program to start.
    fn discord() -> [Pin; 3] {
        ["Discord", "DiscordCanary", "DiscordPTB"].map(|name| {
            pin(
                &format!(r"{LOCAL}\{}\update.exe", name.to_lowercase()),
                None,
                &format!("--processStart {name}.exe"),
            )
        })
    }

    #[test]
    fn a_program_its_updater_opens_joins_the_updater_s_pin() {
        let pins = discord();
        for (folder, pin) in ["discord", "discordcanary", "discordptb"].iter().zip(&pins) {
            let window = format!(r"{LOCAL}\{folder}\app-1.0.9175\{folder}.exe");
            assert_eq!(pin_of(&window, None, &pins), Some(pin.id.as_str()));
        }
        // What else runs beside it is not it.
        let other = format!(r"{LOCAL}\discord\app-1.0.9175\modules\overlay.exe");
        assert_eq!(pin_of(&other, None, &pins), None);
        let other = format!(r"{LOCAL}\discordcanary2\app-1.0.9175\discordcanary.exe");
        assert_eq!(pin_of(&other, None, &pins), None);
    }

    #[test]
    fn an_updater_whose_shortcut_is_gone_still_has_its_program() {
        let pins = [pin(&format!(r"{LOCAL}\discordcanary\update.exe"), None, "")];
        let window = format!(r"{LOCAL}\discordcanary\app-1.0.812\discordcanary.exe");
        assert_eq!(pin_of(&window, None, &pins), Some(pins[0].id.as_str()));
        let deeper = format!(r"{LOCAL}\discordcanary\app-1.0.812\sub\helper.exe");
        assert_eq!(pin_of(&deeper, None, &pins), None);
    }

    #[test]
    fn a_program_pinned_before_it_updated_itself_keeps_its_pin() {
        let pins = [
            pin(r"c:\apps\chat\app-4.41.98\chat.exe", None, ""),
            pin(r"c:\apps\notes\notes.exe", None, ""),
        ];
        let of = |id: &str| pin_of(id, None, &pins);
        assert_eq!(
            of(r"c:\apps\chat\app-4.42.1\chat.exe"),
            Some(pins[0].id.as_str())
        );
        // The small program above the versions starts the newest.
        assert_eq!(
            of(r"c:\apps\notes\app-2.0.0\notes.exe"),
            Some(pins[1].id.as_str())
        );
        assert_eq!(of(r"c:\apps\chat\app-4.42.1\crash.exe"), None);
        assert_eq!(of(r"c:\apps\app-store\chat.exe"), None);
    }

    #[test]
    fn the_identity_windows_gives_both_comes_before_the_program() {
        let pins = [
            pin(r"c:\apps\host.exe", Some("Vendor.Other"), ""),
            pin(r"c:\apps\start.exe", Some("Vendor.App"), ""),
        ];
        let of = |id: &str, app: Option<&str>| pin_of(id, app, &pins);
        assert_eq!(
            of(r"d:\elsewhere\app.exe", Some("vendor.app")),
            Some(pins[1].id.as_str())
        );
        assert_eq!(of(r"d:\elsewhere\app.exe", Some("Vendor.Third")), None);
        assert_eq!(of(r"d:\elsewhere\app.exe", None), None);
    }

    #[test]
    fn a_packaged_app_joins_its_pin_however_either_is_known() {
        let app = format!("{APPS_FOLDER}Vendor.App_1a2b3c4d5e6f7!App");
        let other = format!("{APPS_FOLDER}Vendor.App_1a2b3c4d5e6f7!Settings");
        let old = r"c:\program files\windowsapps\vendor.app_1.0.0.0_x64__1a2b3c4d5e6f7\app\app.exe";
        let new = r"c:\program files\windowsapps\vendor.app_1.2.0.0_x64__1a2b3c4d5e6f7\app\app.exe";
        let alias = format!(r"{LOCAL}\microsoft\windowsapps\vendor.app_1a2b3c4d5e6f7\app.exe");
        let by_id = [pin(&app, None, "")];
        let by_program = [pin(old, None, "")];
        let by_alias = [pin(&alias, None, "")];
        for window in [app.as_str(), new] {
            for pins in [&by_id, &by_program, &by_alias] {
                assert_eq!(pin_of(window, None, pins), Some(pins[0].id.as_str()));
            }
        }
        // Another app of the package has its own button.
        assert_eq!(pin_of(&other, None, &by_id), None);
        let near = r"c:\program files\windowsapps\vendor.app2_1.0.0.0_x64__1a2b3c4d5e6f7\app.exe";
        assert_eq!(pin_of(near, None, &by_id), None);
    }

    #[test]
    fn spotify_and_steam_join_their_pins() {
        let spotify = r"c:\users\x\appdata\roaming\spotify\spotify.exe";
        let store = format!("{APPS_FOLDER}SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify");
        let steam = r"c:\program files (x86)\steam\steam.exe";
        let pins = [
            pin(spotify, None, ""),
            pin(&store, None, ""),
            pin(steam, None, ""),
        ];
        let of = |id: &str| pin_of(id, None, &pins);
        assert_eq!(of(spotify), Some(spotify));
        assert_eq!(of(&store), Some(store.as_str()));
        let helper = r"c:\program files (x86)\steam\bin\cef\cef.win7x64\steamwebhelper.exe";
        assert_eq!(of(helper), Some(steam));
        // A game is itself, though it stands in Steam's folder.
        let game = r"c:\program files (x86)\steam\steamapps\common\game\game.exe";
        assert_eq!(of(game), None);
    }

    #[test]
    fn vanta_s_own_window_joins_vanta_s_pin() {
        let own = std::env::current_exe().unwrap();
        let own = crate::tracker::normalize_id(&own.to_string_lossy());
        let pins = [pin(r"c:\apps\other.exe", None, ""), pin(&own, None, "")];
        assert_eq!(pin_of(&own, None, &pins), Some(own.as_str()));
    }

    #[test]
    fn a_browser_s_profile_is_told_apart_from_its_browser() {
        let profile = "vanta:browser-profile:61/62/63/";
        let pins = [pin(r"c:\apps\browser.exe", Some("Browser"), "")];
        assert_eq!(pin_of(profile, Some("Browser"), &pins), None);
    }

    #[test]
    fn what_a_launcher_starts_is_read_from_its_arguments() {
        for (arguments, program) in [
            ("--processStart Discord.exe", Some("discord.exe")),
            ("--processStart=\"My App.exe\" -a b", Some("my app.exe")),
            ("--processStart \"Slack.exe\"", Some("slack.exe")),
            ("--processStartAndWait Teams.exe", Some("teams.exe")),
            (r"-x --processStart bin\App.exe", Some("app.exe")),
            ("--processStart", None),
            ("--uninstall", None),
            ("", None),
        ] {
            assert_eq!(started(arguments).as_deref(), program, "{arguments}");
        }
    }
}
