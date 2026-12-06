//! Windows notifications sent by VANTA itself (#447): a toast under the
//! app's own app id, so Windows shows "VANTA" and its icon as the sender
//! and lists VANTA in its notification settings. They used to come from a
//! hidden PowerShell balloon, which showed as "Windows PowerShell".
//!
//! An unpackaged app gets a name and icon for its app id from
//! `HKCU\Software\Classes\AppUserModelId\<id>` ([`register`], at start-up);
//! the uninstaller removes the key.
//!
//! Windows can turn the notifications off (#449): [`watch_setting`] reads
//! the setting in the background and [`off`] says why, so Settings and Status
//! can tell the user instead of alerts silently not showing.

#![allow(unsafe_code)]

pub use crate::banner::Kind;
use crate::problems::NotificationsOff;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

/// The app id toasts are sent under. The uninstaller (`build/installer.nsi`)
/// deletes its registry key — keep the two in step.
pub const APP_ID: &str = "com.vanta.app";

const ICON_PNG: &[u8] = include_bytes!("../../assets/icon-256.png");
const ICON_FILE: &str = "vanta-notification-icon.png";

/// Gives the app id its name and icon: writes the icon next to the settings
/// in `dir` and the registry key. Cheap — run once at start-up. Errors only
/// cost the name and icon (the toast still shows), so they're returned for
/// the log, not raised.
pub fn register(dir: &Path) -> Result<(), String> {
    register_at(dir, &app_id_key(APP_ID))
}

/// The HKCU key that names an app id.
fn app_id_key(app_id: &str) -> String {
    format!(r"Software\Classes\AppUserModelId\{app_id}")
}

fn register_at(dir: &Path, key_path: &str) -> Result<(), String> {
    let icon = dir.join(ICON_FILE);
    if std::fs::read(&icon).ok().as_deref() != Some(ICON_PNG) {
        std::fs::write(&icon, ICON_PNG).map_err(|e| format!("icon: {e}"))?;
    }
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(key_path)
        .map_err(|e| format!("registry: {e}"))?;
    crate::counters::count("registry: value written");
    key.set_value("DisplayName", &"VANTA")
        .and_then(|()| key.set_value("IconUri", &icon.to_string_lossy().into_owned()))
        .map_err(|e| format!("registry: {e}"))
}

/// Tells the user something, as a plain note. See [`send_as`].
pub fn send(title: &str, message: &str) -> Result<(), String> {
    send_as(Kind::Note, title, message)
}

/// Tells the user something: VANTA's own card on the screen
/// ([`crate::banner`]), and a quiet entry in Windows' notification centre.
/// The card is VANTA's and doesn't wait on Windows' notification settings;
/// only during a game filling the screen or a presentation is none shown,
/// and Windows decides what becomes of its own.
/// Call it off the UI thread: the first WinRT call loads the notification
/// platform.
pub fn send_as(kind: Kind, title: &str, message: &str) -> Result<(), String> {
    // The master switch silences everything.
    if !crate::alerts::all_on() {
        return Ok(());
    }
    use ::windows::core::HSTRING;
    use ::windows::Data::Xml::Dom::XmlDocument;
    use ::windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

    // Shown by Windows, outside egui: translated here.
    let title = crate::i18n::translate(title).unwrap_or_else(|| title.to_owned());
    let message = crate::i18n::translate(message).unwrap_or_else(|| message.to_owned());
    let (title, message) = (title.as_str(), message.as_str());
    // Do not disturb by itself: during a game or a recording it waits in
    // Windows' notification centre, or is said over the game.
    let carded = match crate::alerts::say_now(kind == Kind::Critical) {
        crate::alerts::Say::Card => crate::banner::show(kind, title, message),
        crate::alerts::Say::OverGame => {
            use crate::capture_link::Notice;
            let notice = if kind == Kind::Critical {
                Notice::Problem
            } else {
                Notice::Done
            };
            crate::capture_link::show_notice(title, message, notice);
            true
        }
        crate::alerts::Say::Wait => true,
    };
    // WinRT needs an apartment on this thread; "already initialised" is fine.
    // SAFETY: plain values, no pointers.
    let _ = unsafe {
        ::windows::Win32::System::WinRT::RoInitialize(
            ::windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
        )
    };
    let show = || -> ::windows::core::Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(toast_xml(title, message)))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        // The card is what shows (or nothing may now); Windows only keeps
        // the entry.
        if carded {
            toast.SetSuppressPopup(true)?;
        }
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)
    };
    show().map_err(|e| e.to_string())
}

/// Windows' notification setting for VANTA, as last read, stored with
/// [`to_code`]: 0 on (or not read yet).
static SETTING: AtomicU8 = AtomicU8::new(0);
/// A read is under way.
static READING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Why Windows doesn't show VANTA' notifications, if it doesn't: what was
/// last read, and a new read started for the next call (a WinRT call, on a
/// thread of its own). Nothing is read while nobody asks.
pub fn off() -> Option<NotificationsOff> {
    if !READING.swap(true, Ordering::Relaxed) {
        std::thread::spawn(|| {
            SETTING.store(to_code(read_setting()), Ordering::Relaxed);
            READING.store(false, Ordering::Relaxed);
        });
    }
    from_code(SETTING.load(Ordering::Relaxed))
}

fn to_code(off: Option<NotificationsOff>) -> u8 {
    match off {
        None => 0,
        Some(NotificationsOff::ForTztRig) => 1,
        Some(NotificationsOff::ForAllApps) => 2,
        Some(NotificationsOff::ByPolicy) => 3,
    }
}

fn from_code(code: u8) -> Option<NotificationsOff> {
    match code {
        1 => Some(NotificationsOff::ForTztRig),
        2 => Some(NotificationsOff::ForAllApps),
        3 => Some(NotificationsOff::ByPolicy),
        _ => None,
    }
}

/// `None` when notifications show, or when the setting can't be read
/// (nothing to tell the user then).
fn read_setting() -> Option<NotificationsOff> {
    use ::windows::core::HSTRING;
    use ::windows::UI::Notifications::ToastNotificationManager;
    // SAFETY: plain values, no pointers; "already initialised" is fine.
    let _ = unsafe {
        ::windows::Win32::System::WinRT::RoInitialize(
            ::windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
        )
    };
    let setting = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))
        .and_then(|notifier| notifier.Setting())
        .ok()?;
    off_for(setting)
}

fn off_for(setting: ::windows::UI::Notifications::NotificationSetting) -> Option<NotificationsOff> {
    use ::windows::UI::Notifications::NotificationSetting as S;
    match setting {
        S::DisabledForApplication => Some(NotificationsOff::ForTztRig),
        S::DisabledForUser => Some(NotificationsOff::ForAllApps),
        S::DisabledByGroupPolicy => Some(NotificationsOff::ByPolicy),
        _ => None,
    }
}

/// Opens Windows' notification settings, where VANTA is listed.
pub fn open_windows_settings() {
    use windows::core::w;
    // SAFETY: static NUL-terminated strings; no window.
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:notifications"),
            None,
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

/// The toast's XML: a title line and a message line.
fn toast_xml(title: &str, message: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        escape(title),
        escape(message)
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uninstaller_removes_the_key_the_app_creates() {
        let installer = include_str!("../../build/installer.nsi");
        let line = format!(r#"DeleteRegKey HKCU "{}""#, app_id_key(APP_ID));
        assert!(installer.contains(&line), "installer.nsi lacks: {line}");
    }

    #[test]
    fn registering_writes_the_name_and_an_icon_that_exists() {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let dir = std::env::temp_dir().join(format!("vanta-notify-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A key of its own, never the real app id's.
        let key_path = app_id_key(&format!("{APP_ID}.test-{}", std::process::id()));

        let result = register_at(&dir, &key_path);
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let read = hkcu.open_subkey(&key_path).map(|k| {
            (
                k.get_value::<String, _>("DisplayName"),
                k.get_value::<String, _>("IconUri"),
            )
        });
        // Clean up before asserting.
        let _ = hkcu.delete_subkey_all(&key_path);
        let icon_bytes = std::fs::read(dir.join(ICON_FILE));
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(result, Ok(()));
        let (name, icon) = read.expect("key written");
        assert_eq!(name.unwrap(), "VANTA");
        assert_eq!(icon.unwrap(), dir.join(ICON_FILE).to_string_lossy());
        assert_eq!(icon_bytes.unwrap(), ICON_PNG);
    }

    #[test]
    fn the_stored_setting_reads_back_as_written() {
        for off in [
            None,
            Some(NotificationsOff::ForTztRig),
            Some(NotificationsOff::ForAllApps),
            Some(NotificationsOff::ByPolicy),
        ] {
            assert_eq!(from_code(to_code(off)), off);
        }
    }

    #[test]
    fn windows_settings_map_to_the_reason_notifications_are_off() {
        use ::windows::UI::Notifications::NotificationSetting as S;
        assert_eq!(off_for(S::Enabled), None);
        assert_eq!(
            off_for(S::DisabledForApplication),
            Some(NotificationsOff::ForTztRig)
        );
        assert_eq!(
            off_for(S::DisabledForUser),
            Some(NotificationsOff::ForAllApps)
        );
        assert_eq!(
            off_for(S::DisabledByGroupPolicy),
            Some(NotificationsOff::ByPolicy)
        );
        // Packaged apps only; not something a user can change.
        assert_eq!(off_for(S::DisabledByManifest), None);
    }

    #[test]
    fn title_and_message_are_escaped_into_the_toast() {
        assert_eq!(
            toast_xml("Fan & <safety>", "CPU \"hot\" — it's 95 °C"),
            "<toast><visual><binding template=\"ToastGeneric\">\
             <text>Fan &amp; &lt;safety&gt;</text>\
             <text>CPU &quot;hot&quot; — it&apos;s 95 °C</text>\
             </binding></visual></toast>"
        );
    }
}
