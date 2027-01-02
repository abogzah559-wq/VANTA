//! Every tweak: the well-known ones from Windows tuning tools, written out
//! as the values they change.

use super::{Group, Hive, Op, Restart, Risk, Start, Tweak, Val};
use crate::os::caps::{Feature, Windows};

fn reg(hive: Hive, path: &'static str, name: &'static str, on: Val, off: Val) -> Op {
    Op::Reg {
        hive,
        path,
        name,
        on,
        off,
    }
}

/// A user value: `on` when the tweak is on, `off` (Windows' default) else.
fn u(path: &'static str, name: &'static str, on: u32, off: u32) -> Op {
    reg(Hive::User, path, name, Val::Dword(on), Val::Dword(off))
}

/// A user value that Windows doesn't have by default.
fn u_new(path: &'static str, name: &'static str, on: u32) -> Op {
    reg(Hive::User, path, name, Val::Dword(on), Val::Missing)
}

/// A machine value Windows doesn't have by default (a policy).
fn m(path: &'static str, name: &'static str, on: u32) -> Op {
    reg(Hive::Machine, path, name, Val::Dword(on), Val::Missing)
}

/// A machine value with a default of its own.
fn m2(path: &'static str, name: &'static str, on: u32, off: u32) -> Op {
    reg(Hive::Machine, path, name, Val::Dword(on), Val::Dword(off))
}

fn svc(name: &'static str, on: Start, off: Start) -> Op {
    Op::Service { name, on, off }
}

const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const CDM: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
const MM: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile";
const GAME_BAR: &str = r"Software\Microsoft\GameBar";

fn t(
    id: &'static str,
    group: Group,
    title: &'static str,
    what: &'static str,
    restart: Restart,
    ops: Vec<Op>,
) -> Tweak {
    Tweak {
        id,
        group,
        title,
        what,
        restart,
        ops,
        check: None,
        by_itself: || false,
        risk: Risk::Safe,
        needs: None,
        until: None,
        retired: false,
    }
}

/// Tweaks with no effect on the Windows VANTA supports (`07` P2's review),
/// kept for the records of them.
pub const RETIRED: [&str; 12] = [
    "cortana_off",
    "wifi_sense_off",
    "meet_now_off",
    "chat_button_off",
    "people_button_off",
    "remote_registry_off",
    "fax_off",
    "svchost_grouping",
    // Their keys refuse even an administrator's writes (seen in the lab
    // VM): Windows 11 keeps them for itself.
    "diagtrack_logger_off",
    "widgets_off",
    // The longer turns it asks for are the ones Windows gives the window in
    // front already.
    "foreground_boost",
    // Read only where a policy also sets the day updates install, and not
    // among the policies Windows 11 reads.
    "no_auto_reboot",
];

/// Tweaks with no effect from a build of Windows on.
const UNTIL: [(&str, u32); 1] = [
    // From Windows 11 24H2 on, Copilot is an app pinned to the taskbar
    // like any other: the button this one hides is gone.
    ("copilot_button_off", 26100),
];

/// Tweaks that turn off a part of Windows someone may use.
const REVIEW: [&str; 17] = [
    "search_index_off",
    "sysmain_off",
    "hibernate_off",
    "fast_startup_off",
    "print_spooler_off",
    "onedrive_off",
    "location_off",
    "error_reporting_off",
    "telemetry_off",
    "background_apps_off",
    "find_my_device_off",
    "remote_assistance_off",
    "maps_retail_off",
    "storage_sense_off",
    "fse_off",
    "no_auto_reboot",
    "auto_end_tasks",
];

/// Tweaks that change how Windows schedules, powers, updates or starts.
const ADVANCED: [&str; 11] = [
    "power_ultimate",
    "hags_on",
    "games_priority",
    "foreground_boost",
    "network_throttling_off",
    "power_throttling_off",
    "maintenance_off",
    "driver_updates_off",
    "update_pause_long",
    "prefer_ipv4",
    "faster_shutdown",
];

/// Tweaks under the Network chip.
pub const NETWORK: [&str; 4] = [
    "network_throttling_off",
    "prefer_ipv4",
    "delivery_optimization_off",
    "webdav_limit",
];

/// Tweaks for what only Windows 10 has.
const WINDOWS_10: [&str; 4] = [
    "news_interests_off",
    "ink_workspace_off",
    "full_path_title",
    "copilot_off",
];

/// Tweaks for what only Windows 11 has.
const WINDOWS_11: [&str; 8] = [
    "classic_context_menu",
    "end_task_on",
    "start_more_pins",
    "compact_view",
    "start_recommended_off",
    "settings_ads_off",
    "click_to_do_off",
    "recall_off",
];

/// Tweaks made of policies only Enterprise and Education read.
const ENTERPRISE: [&str; 2] = ["consumer_features_off", "spotlight_off"];

/// `t` with its risk, the capability and the Windows it needs and whether
/// it is retired, from the lists above.
fn mark(mut t: Tweak) -> Tweak {
    let id = &t.id;
    t.risk = if ADVANCED.contains(id) {
        Risk::Advanced
    } else if REVIEW.contains(id) {
        Risk::Review
    } else {
        Risk::Safe
    };
    t.needs = if WINDOWS_10.contains(id) {
        Some(Feature::Windows10Tweaks)
    } else if WINDOWS_11.contains(id) {
        Some(Feature::Windows11Tweaks)
    } else if ENTERPRISE.contains(id) {
        Some(Feature::EnterpriseTweaks)
    } else {
        None
    };
    t.until = UNTIL.iter().find(|(u, _)| u == id).map(|(_, build)| *build);
    t.retired = RETIRED.contains(id);
    t
}

/// Whether Game Mode is on: Windows has it on until something turns it off.
fn game_mode(value: &Val) -> bool {
    *value != Val::Dword(0)
}

fn game_mode_on() -> Option<bool> {
    let value = super::sys::read(Hive::User, GAME_BAR, "AutoGameModeEnabled");
    Some(game_mode(&value))
}

/// Whether shaking a window leaves the others alone: with no value
/// Windows 11 has shaking off, Windows 10 on.
fn no_shaking(value: &Val, eleven: bool) -> bool {
    match value {
        Val::Missing => eleven,
        value => *value != Val::Dword(0),
    }
}

fn aero_shake_off() -> Option<bool> {
    let value = super::sys::read(Hive::User, ADV, "DisallowShaking");
    Some(no_shaking(&value, Windows::this().is_11()))
}

fn hibernate_off() -> Option<bool> {
    // Only a PC that can hibernate has it to turn off (a virtual machine's
    // firmware may not).
    if !super::sys::can_hibernate() {
        return None;
    }
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    Some(!std::path::Path::new(&format!(r"{drive}\hiberfil.sys")).exists())
}

pub fn all() -> Vec<Tweak> {
    use Group::*;
    use Restart::*;
    let all = vec![
        // ── Games and performance ───────────────────────────────────────
        Tweak {
            check: Some(game_mode_on),
            by_itself: || game_mode(&Val::Missing),
            ..t(
                "game_mode_on",
                Gaming,
                "Game Mode",
                "Windows puts the game first: fewer background tasks and updates while you play.",
                None,
                vec![
                    u(GAME_BAR, "AutoGameModeEnabled", 1, 0),
                    m(r"SOFTWARE\Microsoft\GameBar", "AllowAutoGameMode", 1),
                ],
            )
        },
        t(
            "game_dvr_off",
            Gaming,
            "Turn off Xbox Game Bar recording",
            "Stops Windows recording games in the background (Game DVR). VANTA records instead, on the graphics card.",
            None,
            vec![
                u(r"System\GameConfigStore", "GameDVR_Enabled", 0, 1),
                u_new(r"Software\Microsoft\Windows\CurrentVersion\GameDVR", "AppCaptureEnabled", 0),
                m(r"SOFTWARE\Policies\Microsoft\Windows\GameDVR", "AllowGameDVR", 0),
            ],
        ),
        t(
            "power_ultimate",
            Gaming,
            "Ultimate Performance power plan",
            "The processor never slows down to save power. Uses more electricity; best for desktops.",
            None,
            vec![Op::Plan { on: super::PLAN }],
        ),
        t(
            "fse_off",
            Gaming,
            "Turn off full-screen optimisations",
            "Games in exclusive full screen run as they were made to, which some find smoother.",
            None,
            vec![
                u(r"System\GameConfigStore", "GameDVR_FSEBehaviorMode", 2, 0),
                u_new(r"System\GameConfigStore", "GameDVR_HonorUserFSEBehaviorMode", 1),
                u_new(r"System\GameConfigStore", "GameDVR_DXGIHonorFSEWindowsCompatible", 1),
            ],
        ),
        t(
            "hags_on",
            Gaming,
            "Hardware-accelerated GPU scheduling",
            "The graphics card schedules its own work: a little less latency on recent cards.",
            Reboot,
            vec![m(r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode", 2)],
        ),
        t(
            "games_priority",
            Gaming,
            "Games get priority",
            "Games that ask Windows for steady turns on the processor get them before other programs. Games that don't ask run as before.",
            None,
            vec![
                // Windows reads neither the graphics nor the disk priority,
                // and passes over the priority of a "High" category.
                Op::Dropped(Box::new(m2(MM_GAMES, "GPU Priority", 8, 8))),
                Op::Dropped(Box::new(m2(MM_GAMES, "Priority", 6, 2))),
                reg(
                    Hive::Machine,
                    MM_GAMES,
                    "Scheduling Category",
                    Val::Sz("High".into()),
                    Val::Sz("Medium".into()),
                ),
                Op::Dropped(Box::new(reg(
                    Hive::Machine,
                    MM_GAMES,
                    "SFIO Priority",
                    Val::Sz("High".into()),
                    Val::Sz("Normal".into()),
                ))),
            ],
        ),
        t(
            "network_throttling_off",
            Gaming,
            "No network throttling",
            "Windows stops holding back network traffic while sound or video plays.",
            Reboot,
            vec![
                m2(MM, "NetworkThrottlingIndex", 0xFFFF_FFFF, 10),
                m2(MM, "SystemResponsiveness", 10, 20),
            ],
        ),
        t(
            "power_throttling_off",
            Gaming,
            "No power throttling",
            "Programs in the background keep full speed instead of being slowed to save power.",
            Reboot,
            vec![m(
                r"SYSTEM\CurrentControlSet\Control\Power\PowerThrottling",
                "PowerThrottlingOff",
                1,
            )],
        ),
        t(
            "mouse_accel_off",
            Gaming,
            "Turn off mouse acceleration",
            "The pointer moves the same distance however fast you move the mouse: steadier aim.",
            SignOut,
            vec![
                reg(Hive::User, r"Control Panel\Mouse", "MouseSpeed", Val::Sz("0".into()), Val::Sz("1".into())),
                reg(Hive::User, r"Control Panel\Mouse", "MouseThreshold1", Val::Sz("0".into()), Val::Sz("6".into())),
                reg(Hive::User, r"Control Panel\Mouse", "MouseThreshold2", Val::Sz("0".into()), Val::Sz("10".into())),
            ],
        ),
        t(
            "sysmain_off",
            Gaming,
            "Turn off SysMain (Superfetch)",
            "Stops Windows preloading programs into memory. Frees memory and disk activity; programs may open a little slower.",
            None,
            vec![svc("SysMain", Start::Disabled, Start::Auto)],
        ),
        t(
            "search_index_off",
            Gaming,
            "Turn off search indexing",
            "Stops Windows indexing files in the background. Searching the Start menu and Explorer gets slower.",
            None,
            vec![svc("WSearch", Start::Disabled, Start::DelayedAuto)],
        ),
        t(
            "startup_delay_off",
            Gaming,
            "No start-up delay",
            "Programs that start with Windows start at once, without Windows' few seconds of waiting.",
            SignOut,
            vec![u_new(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize",
                "StartupDelayInMSec",
                0,
            )],
        ),
        t(
            "menu_delay_off",
            Gaming,
            "Instant menus",
            "Menus open without Windows' short delay.",
            SignOut,
            vec![reg(
                Hive::User,
                r"Control Panel\Desktop",
                "MenuShowDelay",
                Val::Sz("0".into()),
                Val::Sz("400".into()),
            )],
        ),
        t(
            "background_apps_off",
            Gaming,
            "No apps in the background",
            "Store apps stop running in the background when you aren't using them.",
            None,
            vec![
                u_new(
                    r"Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications",
                    "GlobalUserDisabled",
                    1,
                ),
                // Windows 11 reads this one (the first is Windows 10's).
                m(r"SOFTWARE\Policies\Microsoft\Windows\AppPrivacy", "LetAppsRunInBackground", 2),
            ],
        ),
        Tweak {
            check: Some(hibernate_off),
            ..t(
                "hibernate_off",
                Gaming,
                "Turn off hibernation",
                "Frees the space hibernation reserves on drive C (often several GB) and turns off fast start-up.",
                None,
                vec![Op::Cmd {
                    on: &["powercfg", "/hibernate", "off"],
                    off: &["powercfg", "/hibernate", "on"],
                }],
            )
        },
        t(
            "maintenance_off",
            Gaming,
            "Turn off automatic maintenance",
            "Windows stops its scheduled maintenance (defragmenting, scans) that can start in the middle of a game.",
            None,
            vec![m(
                r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\Maintenance",
                "MaintenanceDisabled",
                1,
            )],
        ),
        // ── Privacy ─────────────────────────────────────────────────────
        t(
            "telemetry_off",
            Privacy,
            "Turn off telemetry",
            "Windows sends Microsoft as little usage data as it allows, and its tracking services stop.",
            None,
            vec![
                m(r"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "AllowTelemetry", 0),
                // Windows writes this one itself from the policy above.
                Op::Dropped(Box::new(m(
                    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\DataCollection",
                    "AllowTelemetry",
                    0,
                ))),
                svc("DiagTrack", Start::Disabled, Start::Auto),
                svc("dmwappushservice", Start::Disabled, Start::Manual),
            ],
        ),
        t(
            "activity_history_off",
            Privacy,
            "Turn off activity history",
            "Windows stops keeping (and sending) a timeline of the apps and files you use.",
            None,
            vec![
                m(r"SOFTWARE\Policies\Microsoft\Windows\System", "EnableActivityFeed", 0),
                m(r"SOFTWARE\Policies\Microsoft\Windows\System", "PublishUserActivities", 0),
                m(r"SOFTWARE\Policies\Microsoft\Windows\System", "UploadUserActivities", 0),
            ],
        ),
        t(
            "location_off",
            Privacy,
            "Turn off location",
            "Apps and Windows can no longer ask where you are.",
            None,
            vec![reg(
                Hive::Machine,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location",
                "Value",
                Val::Sz("Deny".into()),
                Val::Sz("Allow".into()),
            )],
        ),
        t(
            "advertising_id_off",
            Privacy,
            "Turn off the advertising ID",
            "Apps can no longer use an ID to show you ads based on what you do.",
            None,
            vec![
                u(r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo", "Enabled", 0, 1),
                m(r"SOFTWARE\Policies\Microsoft\Windows\AdvertisingInfo", "DisabledByGroupPolicy", 1),
            ],
        ),
        t(
            "tailored_off",
            Privacy,
            "No tailored experiences",
            "Microsoft stops using your diagnostic data for tips, ads and suggestions.",
            None,
            vec![u(
                r"Software\Microsoft\Windows\CurrentVersion\Privacy",
                "TailoredExperiencesWithDiagnosticDataEnabled",
                0,
                1,
            )],
        ),
        t(
            "feedback_off",
            Privacy,
            "No feedback requests",
            "Windows stops asking for your opinion.",
            None,
            vec![
                u_new(r"Software\Microsoft\Siuf\Rules", "NumberOfSIUFInPeriod", 0),
                m(r"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "DoNotShowFeedbackNotifications", 1),
                u_new(r"Software\Microsoft\Siuf\Rules", "PeriodInNanoSeconds", 0),
            ],
        ),
        t(
            "language_list_off",
            Privacy,
            "Keep your language list to yourself",
            "Windows apps no longer tell websites which languages you use (browsers send their own list).",
            None,
            vec![u_new(r"Control Panel\International\User Profile", "HttpAcceptLanguageOptOut", 1)],
        ),
        t(
            "app_tracking_off",
            Privacy,
            "Don't track app launches",
            "Windows stops recording which programs you open to rank them in Start and search.",
            Explorer,
            vec![u(ADV, "Start_TrackProgs", 0, 1)],
        ),
        t(
            "error_reporting_off",
            Privacy,
            "Turn off error reporting",
            "Crash reports are no longer sent to Microsoft.",
            None,
            vec![
                m(r"SOFTWARE\Microsoft\Windows\Windows Error Reporting", "Disabled", 1),
                svc("WerSvc", Start::Disabled, Start::Manual),
            ],
        ),
        t(
            "copilot_off",
            Privacy,
            "Turn off Copilot",
            "Turns off the Copilot sidebar.",
            Explorer,
            vec![
                u_new(r"Software\Policies\Microsoft\Windows\WindowsCopilot", "TurnOffWindowsCopilot", 1),
                m(r"SOFTWARE\Policies\Microsoft\Windows\WindowsCopilot", "TurnOffWindowsCopilot", 1),
            ],
        ),
        t(
            "recall_off",
            Privacy,
            "Turn off Recall",
            "Windows stops taking snapshots of your screen to search later (on PCs that have Recall).",
            None,
            vec![
                m(r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI", "DisableAIDataAnalysis", 1),
                u_new(r"Software\Policies\Microsoft\Windows\WindowsAI", "DisableAIDataAnalysis", 1),
            ],
        ),
        t(
            "cortana_off",
            Privacy,
            "Turn off Cortana",
            "Cortana no longer runs or listens.",
            None,
            vec![m(r"SOFTWARE\Policies\Microsoft\Windows\Windows Search", "AllowCortana", 0)],
        ),
        t(
            "bing_search_off",
            Privacy,
            "No web results in Start",
            "Searching in Start finds your apps and files only, without Bing results from the web.",
            Explorer,
            vec![
                u_new(r"Software\Microsoft\Windows\CurrentVersion\Search", "BingSearchEnabled", 0),
                u_new(r"Software\Microsoft\Windows\CurrentVersion\Search", "CortanaConsent", 0),
                u_new(r"Software\Policies\Microsoft\Windows\Explorer", "DisableSearchBoxSuggestions", 1),
            ],
        ),
        t(
            "wifi_sense_off",
            Privacy,
            "Turn off Wi-Fi Sense",
            "Windows stops joining suggested open networks and sharing networks with contacts.",
            None,
            vec![
                m(r"SOFTWARE\Microsoft\PolicyManager\default\WiFi\AllowWiFiHotSpotReporting", "Value", 0),
                m(r"SOFTWARE\Microsoft\PolicyManager\default\WiFi\AllowAutoConnectToWiFiSenseHotspots", "Value", 0),
            ],
        ),
        t(
            "edge_background_off",
            Privacy,
            "Edge doesn't run in the background",
            "Microsoft Edge stops starting with Windows and staying open after you close it.",
            None,
            vec![
                m(r"SOFTWARE\Policies\Microsoft\Edge", "StartupBoostEnabled", 0),
                m(r"SOFTWARE\Policies\Microsoft\Edge", "BackgroundModeEnabled", 0),
            ],
        ),
        t(
            "powershell_telemetry_off",
            Privacy,
            "Turn off PowerShell telemetry",
            "PowerShell 7 stops sending usage data.",
            SignOut,
            vec![reg(
                Hive::Machine,
                r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
                "POWERSHELL_TELEMETRY_OPTOUT",
                Val::Sz("1".into()),
                Val::Missing,
            )],
        ),
        // ── File Explorer ───────────────────────────────────────────────
        t(
            "show_file_extensions",
            Files,
            "Show file extensions",
            "File names show their type (.exe, .jpg…), so a program can't pose as a picture.",
            Explorer,
            vec![u(ADV, "HideFileExt", 0, 1)],
        ),
        t(
            "show_hidden_files",
            Files,
            "Show hidden files",
            "Hidden files and folders show in Explorer, a little faded.",
            Explorer,
            vec![u(ADV, "Hidden", 1, 2)],
        ),
        t(
            "explorer_this_pc",
            Files,
            "Open Explorer at This PC",
            "Explorer opens on your drives instead of Home (Quick access on Windows 10).",
            None,
            vec![u(ADV, "LaunchTo", 1, 2)],
        ),
        t(
            "quick_access_recent_off",
            Files,
            "No recent files in Quick access",
            "Quick access stops listing the files and folders you used lately.",
            Explorer,
            vec![
                u(r"Software\Microsoft\Windows\CurrentVersion\Explorer", "ShowRecent", 0, 1),
                u(r"Software\Microsoft\Windows\CurrentVersion\Explorer", "ShowFrequent", 0, 1),
            ],
        ),
        t(
            "full_path_title",
            Files,
            "Full path in the title",
            "Explorer's title shows the whole path of the folder you are in.",
            Explorer,
            vec![u_new(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\CabinetState",
                "FullPath",
                1,
            )],
        ),
        t(
            "shortcut_text_off",
            Files,
            "No \"- Shortcut\" on new shortcuts",
            "New shortcuts get the program's name only.",
            Explorer,
            vec![reg(
                Hive::User,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\NamingTemplates",
                "ShortcutNameTemplate",
                Val::Sz("\"%s.lnk\"".into()),
                Val::Missing,
            )],
        ),
        t(
            "autoplay_off",
            Files,
            "Turn off AutoPlay",
            "Nothing opens by itself when you plug in a drive, phone or disc.",
            None,
            vec![u(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers",
                "DisableAutoplay",
                1,
                0,
            )],
        ),
        t(
            "classic_context_menu",
            Files,
            "Classic right-click menu (Windows 11)",
            "Right-clicking shows the full menu at once, without \"Show more options\".",
            Explorer,
            vec![reg(
                Hive::User,
                r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32",
                "",
                Val::Sz(String::new()),
                Val::Missing,
            )],
        ),
        t(
            "snap_assist_off",
            Files,
            "No Snap suggestions",
            "Snapping a window to the side no longer offers other windows to fill the rest.",
            None,
            vec![u(ADV, "SnapAssist", 0, 1)],
        ),
        Tweak {
            check: Some(aero_shake_off),
            by_itself: || no_shaking(&Val::Missing, Windows::this().is_11()),
            ..t(
                "aero_shake_off",
                Files,
                "Turn off shake to minimise",
                "Shaking a window by its title no longer minimises all the others.",
                None,
                vec![u(ADV, "DisallowShaking", 1, 0)],
            )
        },
        t(
            "long_paths_on",
            Files,
            "Allow long paths",
            "Programs made for it can use file paths longer than 260 characters.",
            Reboot,
            vec![m2(r"SYSTEM\CurrentControlSet\Control\FileSystem", "LongPathsEnabled", 1, 0)],
        ),
        // ── Taskbar and Start ───────────────────────────────────────────
        t(
            "start_ads_off",
            Taskbar,
            "No ads or suggestions",
            "Start and Settings stop suggesting apps and showing ads, and suggested apps are no longer added quietly.",
            Explorer,
            vec![
                u(CDM, "SystemPaneSuggestionsEnabled", 0, 1),
                u(CDM, "SilentInstalledAppsEnabled", 0, 1),
                u(CDM, "SubscribedContent-338388Enabled", 0, 1),
                u(CDM, "SubscribedContent-338389Enabled", 0, 1),
                u(CDM, "SubscribedContent-353694Enabled", 0, 1),
                u(CDM, "SubscribedContent-353696Enabled", 0, 1),
            ],
        ),
        t(
            "get_more_off",
            Taskbar,
            "No \"Get even more out of Windows\"",
            "Windows stops showing its set-up suggestions after updates.",
            None,
            vec![u_new(
                r"Software\Microsoft\Windows\CurrentVersion\UserProfileEngagement",
                "ScoobeSystemSettingEnabled",
                0,
            )],
        ),
        t(
            "news_interests_off",
            Taskbar,
            "No news and weather (Windows 10)",
            "Removes the news and weather button from the taskbar.",
            Explorer,
            vec![u_new(
                r"Software\Microsoft\Windows\CurrentVersion\Feeds",
                "ShellFeedsTaskbarViewMode",
                2,
            )],
        ),
        t(
            "widgets_off",
            Taskbar,
            "No Widgets (Windows 11)",
            "Removes the Widgets button and its board.",
            Explorer,
            vec![
                // Windows 11 refuses other programs' writes to this one.
                Op::Dropped(Box::new(u(ADV, "TaskbarDa", 0, 1))),
                m(r"SOFTWARE\Policies\Microsoft\Dsh", "AllowNewsAndInterests", 0),
            ],
        ),
        t(
            "meet_now_off",
            Taskbar,
            "Hide Meet Now",
            "Removes the Meet Now camera icon from the taskbar.",
            Explorer,
            vec![u_new(
                r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer",
                "HideSCAMeetNow",
                1,
            )],
        ),
        t(
            "end_task_on",
            Taskbar,
            "\"End task\" on the taskbar (Windows 11)",
            "Right-clicking a taskbar button offers to end the program.",
            None,
            vec![u_new(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings",
                "TaskbarEndTask",
                1,
            )],
        ),
        // ── System and updates ──────────────────────────────────────────
        t(
            "storage_sense_off",
            System,
            "Turn off Storage Sense",
            "Windows stops deleting files on its own to free space.",
            None,
            vec![u_new(
                r"Software\Microsoft\Windows\CurrentVersion\StorageSense\Parameters\StoragePolicy",
                "01",
                0,
            )],
        ),
        t(
            "delivery_optimization_off",
            System,
            "No sharing of updates",
            "Windows stops uploading updates to other PCs on the internet.",
            None,
            vec![m(
                r"SOFTWARE\Policies\Microsoft\Windows\DeliveryOptimization",
                "DODownloadMode",
                0,
            )],
        ),
        t(
            "driver_updates_off",
            System,
            "No drivers from Windows Update",
            "Windows Update stops replacing the drivers you installed (graphics drivers, say).",
            None,
            vec![m(
                r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate",
                "ExcludeWUDriversInQualityUpdate",
                1,
            )],
        ),
        t(
            "no_auto_reboot",
            System,
            "No restart while you're signed in",
            "Windows Update waits for you to restart instead of restarting on its own.",
            None,
            vec![m(
                r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU",
                "NoAutoRebootWithLoggedOnUsers",
                1,
            )],
        ),
        t(
            "lock_screen_off",
            System,
            "Skip the lock screen",
            "Waking the PC goes straight to signing in.",
            None,
            vec![m(r"SOFTWARE\Policies\Microsoft\Windows\Personalization", "NoLockScreen", 1)],
        ),
        t(
            "sticky_keys_off",
            System,
            "No Sticky Keys prompt",
            "Pressing Shift five times (in a game, say) no longer asks to turn on Sticky Keys.",
            SignOut,
            vec![reg(
                Hive::User,
                r"Control Panel\Accessibility\StickyKeys",
                "Flags",
                Val::Sz("506".into()),
                Val::Sz("510".into()),
            )],
        ),
        t(
            "numlock_on",
            System,
            "Num Lock on at start-up",
            "The number pad works from the sign-in screen.",
            Reboot,
            vec![reg(
                Hive::DefaultUser,
                r"Control Panel\Keyboard",
                "InitialKeyboardIndicators",
                Val::Sz("2".into()),
                Val::Sz("2147483648".into()),
            )],
        ),
        t(
            "verbose_status",
            System,
            "Detailed start-up messages",
            "Start-up and shut-down say what Windows is doing instead of \"Please wait\".",
            SignOut,
            vec![m(
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
                "VerboseStatus",
                1,
            )],
        ),
        t(
            "remote_assistance_off",
            System,
            "Turn off Remote Assistance",
            "No one can be invited to see or control this PC through Remote Assistance.",
            None,
            vec![m2(r"SYSTEM\CurrentControlSet\Control\Remote Assistance", "fAllowToGetHelp", 0, 1)],
        ),
        t(
            "remote_registry_off",
            System,
            "Turn off Remote Registry",
            "Other computers can't change this PC's settings over the network.",
            None,
            vec![svc("RemoteRegistry", Start::Disabled, Start::Manual)],
        ),
        t(
            "fax_off",
            System,
            "Turn off the fax service",
            "Stops a service almost nobody uses.",
            None,
            vec![svc("Fax", Start::Disabled, Start::Manual)],
        ),
        t(
            "prefer_ipv4",
            System,
            "Prefer IPv4",
            "Connections try IPv4 first, which avoids slow starts on networks with poor IPv6.",
            Reboot,
            vec![m(r"SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters", "DisabledComponents", 32)],
        ),
        // ── More from the well-known tuning tools ──────────────────────
        t(
            "clipboard_history",
            System,
            "Clipboard history (Win+V)",
            "Win+V shows the last things you copied, not only the latest one.",
            None,
            vec![u(r"Software\Microsoft\Clipboard", "EnableClipboardHistory", 1, 0)],
        ),
        t(
            "fast_startup_off",
            System,
            "Turn off fast start-up",
            "Shutting down really shuts down: drivers and updates start fresh, and dual-boot drives stay safe. Starting takes a few seconds longer.",
            Reboot,
            vec![m2(
                r"SYSTEM\CurrentControlSet\Control\Session Manager\Power",
                "HiberbootEnabled",
                0,
                1,
            )],
        ),
        t(
            "faster_shutdown",
            System,
            "Faster shutdown",
            "Windows waits 2 seconds instead of 5 for services to close when shutting down.",
            Reboot,
            vec![reg(
                Hive::Machine,
                r"SYSTEM\CurrentControlSet\Control",
                "WaitToKillServiceTimeout",
                Val::Sz("2000".into()),
                Val::Sz("5000".into()),
            )],
        ),
        t(
            "auto_end_tasks",
            System,
            "Close frozen programs on shutdown",
            "Shutting down closes the programs that keep it waiting, without asking: unsaved work in them is lost.",
            SignOut,
            vec![reg(
                Hive::User,
                r"Control Panel\Desktop",
                "AutoEndTasks",
                Val::Sz("1".into()),
                Val::Missing,
            )],
        ),
        t(
            "print_spooler_off",
            System,
            "Turn off printing",
            "Stops the Print Spooler service. Only if you never print: printers stop working until you turn it back on.",
            None,
            vec![svc("Spooler", Start::Disabled, Start::Auto)],
        ),
        t(
            "onedrive_off",
            System,
            "Turn off OneDrive",
            "OneDrive stops syncing and starting with Windows. Files already on the PC stay where they are.",
            SignOut,
            vec![m(r"SOFTWARE\Policies\Microsoft\Windows\OneDrive", "DisableFileSyncNGSC", 1)],
        ),
        t(
            "narrator_key_off",
            System,
            "No Narrator shortcut",
            "Win+Ctrl+Enter no longer starts Narrator by accident.",
            None,
            vec![u(r"Software\Microsoft\Narrator\NoRoam", "WinEnterLaunchEnabled", 0, 1)],
        ),
        t(
            "filter_keys_off",
            System,
            "No Filter Keys and Toggle Keys prompts",
            "Holding Shift or pressing Num Lock for long no longer opens accessibility prompts in the middle of a game.",
            SignOut,
            vec![
                reg(
                    Hive::User,
                    r"Control Panel\Accessibility\Keyboard Response",
                    "Flags",
                    Val::Sz("122".into()),
                    Val::Sz("126".into()),
                ),
                reg(
                    Hive::User,
                    r"Control Panel\Accessibility\ToggleKeys",
                    "Flags",
                    Val::Sz("58".into()),
                    Val::Sz("62".into()),
                ),
            ],
        ),
        t(
            "window_animations_off",
            Gaming,
            "Turn off window animations",
            "Windows minimise and restore at once, without zooming: the desktop feels quicker.",
            SignOut,
            vec![reg(
                Hive::User,
                r"Control Panel\Desktop\WindowMetrics",
                "MinAnimate",
                Val::Sz("0".into()),
                Val::Sz("1".into()),
            )],
        ),
        t(
            "taskbar_animations_off",
            Taskbar,
            "Turn off taskbar animations",
            "Taskbar buttons appear and change without animating.",
            Explorer,
            vec![u(ADV, "TaskbarAnimations", 0, 1)],
        ),
        t(
            "aero_peek_off",
            Taskbar,
            "Turn off Peek",
            "Pointing at the corner of the taskbar no longer turns every window see-through.",
            Explorer,
            vec![u(ADV, "DisablePreviewDesktop", 1, 0)],
        ),
        t(
            "chat_button_off",
            Taskbar,
            "Hide Chat (Windows 11)",
            "Removes the Teams Chat button from the taskbar.",
            Explorer,
            vec![u(ADV, "TaskbarMn", 0, 1)],
        ),
        t(
            "copilot_button_off",
            Taskbar,
            "Hide the Copilot button",
            "Removes the Copilot button from the taskbar.",
            Explorer,
            vec![u(ADV, "ShowCopilotButton", 0, 1)],
        ),
        t(
            "people_button_off",
            Taskbar,
            "Hide People (Windows 10)",
            "Removes the People button from the taskbar.",
            Explorer,
            vec![u(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\People",
                "PeopleBand",
                0,
                1,
            )],
        ),
        t(
            "start_more_pins",
            Taskbar,
            "More pins in Start (Windows 11)",
            "Start shows more pinned apps and fewer recommendations.",
            Explorer,
            vec![u(ADV, "Start_Layout", 1, 0)],
        ),
        t(
            "start_recent_docs_off",
            Taskbar,
            "No recent files in Start",
            "Start and Jump Lists stop showing the files you opened lately.",
            Explorer,
            vec![u(ADV, "Start_TrackDocs", 0, 1)],
        ),
        t(
            "start_recently_added_off",
            Taskbar,
            "No \"Recently added\" in Start",
            "Start stops listing the apps you installed lately.",
            Explorer,
            vec![m(r"SOFTWARE\Policies\Microsoft\Windows\Explorer", "HideRecentlyAddedApps", 1)],
        ),
        t(
            "this_pc_on_desktop",
            Files,
            "This PC on the desktop",
            "Puts the This PC icon on the desktop, for your drives in one click.",
            Explorer,
            vec![u_new(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel",
                "{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
                0,
            )],
        ),
        t(
            "compact_view",
            Files,
            "Compact view (Windows 11)",
            "Explorer lists files closer together, as in Windows 10: more files on the screen.",
            Explorer,
            vec![u(ADV, "UseCompactMode", 1, 0)],
        ),
        t(
            "check_boxes",
            Files,
            "Check boxes to select files",
            "A check box beside each file makes picking several easy, with a mouse or a touch screen.",
            Explorer,
            vec![u(ADV, "AutoCheckSelect", 1, 0)],
        ),
        t(
            "separate_process",
            Files,
            "Folders in their own process",
            "Explorer windows run apart from the taskbar: if one freezes, the taskbar and desktop keep working.",
            SignOut,
            vec![u(ADV, "SeparateProcess", 1, 0)],
        ),
        t(
            "lock_screen_tips_off",
            Privacy,
            "No tips on the lock screen",
            "The lock screen shows only your picture, without facts, tips and ads.",
            None,
            vec![
                u(CDM, "RotatingLockScreenOverlayEnabled", 0, 1),
                u(CDM, "SubscribedContent-338387Enabled", 0, 1),
            ],
        ),
        t(
            "windows_tips_off",
            Privacy,
            "No Windows tips",
            "Windows stops popping up tips and tricks as you use it.",
            None,
            vec![u(CDM, "SoftLandingEnabled", 0, 1)],
        ),
        t(
            "lock_screen_notifications_off",
            Privacy,
            "No notifications on the lock screen",
            "Messages and alerts don't show while the PC is locked, so passers-by can't read them.",
            None,
            vec![u_new(
                r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings",
                "NOC_GLOBAL_SETTING_ALLOW_TOASTS_ABOVE_LOCK",
                0,
            )],
        ),
        t(
            "consumer_features_off",
            Privacy,
            "No apps installed on their own",
            "Windows stops installing promoted apps and games (the ones that appear in Start by themselves).",
            None,
            vec![m(
                r"SOFTWARE\Policies\Microsoft\Windows\CloudContent",
                "DisableWindowsConsumerFeatures",
                1,
            )],
        ),
        t(
            "spotlight_off",
            Privacy,
            "Turn off Windows Spotlight",
            "No rotating Bing pictures and their links on the lock screen and desktop.",
            None,
            vec![u_new(
                r"Software\Policies\Microsoft\Windows\CloudContent",
                "DisableWindowsSpotlightFeatures",
                1,
            )],
        ),
        t(
            "ink_workspace_off",
            Privacy,
            "Turn off Windows Ink Workspace",
            "Removes the pen workspace and its suggestions, for PCs without a pen.",
            None,
            vec![m(
                r"SOFTWARE\Policies\Microsoft\WindowsInkWorkspace",
                "AllowWindowsInkWorkspace",
                0,
            )],
        ),
        // ── The middle level's own (see `MEDIUM`) ───────────────────────
        t(
            "foreground_boost",
            Gaming,
            "Favour the app in front",
            "Windows gives the window you are using (the game) longer turns on the processor than what runs behind it.",
            None,
            vec![m2(
                r"SYSTEM\CurrentControlSet\Control\PriorityControl",
                "Win32PrioritySeparation",
                0x26,
                0x2,
            )],
        ),
        t(
            "svchost_grouping",
            Gaming,
            "Fewer service processes",
            "Windows' services share a few processes instead of one each: less memory and fewer threads to schedule.",
            Reboot,
            vec![m(
                r"SYSTEM\CurrentControlSet\Control",
                "SvcHostSplitThresholdInKB",
                0x0400_0000,
            )],
        ),
        t(
            "keyboard_fast",
            Gaming,
            "Fastest key repeat",
            "A held key repeats at once and at the fastest rate.",
            SignOut,
            vec![
                reg(
                    Hive::User,
                    r"Control Panel\Keyboard",
                    "KeyboardDelay",
                    Val::Sz("0".into()),
                    Val::Sz("1".into()),
                ),
                reg(
                    Hive::User,
                    r"Control Panel\Keyboard",
                    "KeyboardSpeed",
                    Val::Sz("31".into()),
                    Val::Sz("31".into()),
                ),
            ],
        ),
        t(
            "hover_fast",
            Files,
            "Faster hover",
            "Tips and previews show as soon as the pointer rests, not after almost half a second.",
            SignOut,
            vec![reg(
                Hive::User,
                r"Control Panel\Mouse",
                "MouseHoverTime",
                Val::Sz("10".into()),
                Val::Sz("400".into()),
            )],
        ),
        t(
            "webdav_limit",
            Files,
            "No size limit on network folders (WebDAV)",
            "Files over 50 MB can be copied from web folders opened in File Explorer.",
            Reboot,
            vec![m2(
                r"SYSTEM\CurrentControlSet\Services\WebClient\Parameters",
                "FileSizeLimitInBytes",
                0xFFFF_FFFF,
                50_000_000,
            )],
        ),
        t(
            "start_recommended_off",
            Taskbar,
            "Fewer recommendations in Start (Windows 11)",
            "Start stops recommending tips, shortcuts and new apps. Enterprise and Education hide the whole Recommended section.",
            Explorer,
            vec![
                m(r"SOFTWARE\Policies\Microsoft\Windows\Explorer", "HideRecommendedSection", 1),
                // Home and Pro read only this one.
                u_new(ADV, "Start_IrisRecommendations", 0),
            ],
        ),
        t(
            "settings_ads_off",
            Privacy,
            "No Microsoft account offers in Settings",
            "Settings stops showing Microsoft 365 and account suggestions at the top.",
            None,
            vec![u(
                r"Software\Microsoft\Windows\CurrentVersion\SystemSettings\AccountNotifications",
                "EnableAccountNotifications",
                0,
                1,
            )],
        ),
        t(
            "update_pause_long",
            System,
            "Pause updates for longer",
            "Windows Update offers pauses far longer than five weeks. Nothing is paused until you choose one there; updates install when you resume.",
            None,
            vec![m(
                r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings",
                "FlightSettingsMaxPauseDays",
                3650,
            )],
        ),
        t(
            "find_my_device_off",
            Privacy,
            "Turn off Find my device",
            "The PC stops sending its location to Microsoft for Find my device.",
            None,
            vec![m(
                r"SOFTWARE\Policies\Microsoft\FindMyDevice",
                "AllowFindMyDevice",
                0,
            )],
        ),
        t(
            "diagtrack_logger_off",
            Privacy,
            "Stop the diagnostics logger",
            "The background log that collects diagnostic data from the moment Windows starts no longer runs.",
            Reboot,
            vec![m2(
                r"SYSTEM\CurrentControlSet\Control\WMI\Autologger\AutoLogger-Diagtrack-Listener",
                "Start",
                0,
                1,
            )],
        ),
        t(
            "click_to_do_off",
            Privacy,
            "Turn off Click to Do (Windows 11)",
            "Windows no longer reads what is on the screen to suggest actions (on Copilot+ PCs, the only ones that have it).",
            None,
            vec![u_new(
                r"Software\Policies\Microsoft\Windows\WindowsAI",
                "DisableClickToDo",
                1,
            )],
        ),
        t(
            "maps_retail_off",
            System,
            "Turn off unused map and demo services",
            "The offline maps updater and the store demo mode no longer run in the background.",
            Reboot,
            vec![
                svc("MapsBroker", Start::Disabled, Start::DelayedAuto),
                svc("RetailDemo", Start::Disabled, Start::Manual),
            ],
        ),
    ];
    all.into_iter().map(mark).collect()
}

/// "Recommended" on the Tweaks page (`07` P2): the middle level's tweaks
/// that are Safe and show on this PC.
pub fn recommended() -> Vec<Tweak> {
    all()
        .into_iter()
        .filter(|t| MEDIUM.contains(&t.id) && t.risk == Risk::Safe && t.shows())
        .collect()
}

/// The middle level of the Tweaks page: proven, safe changes for speed and
/// privacy, chosen together in one go (each one still shows in the full
/// list and can be turned off on its own).
pub const MEDIUM: [&str; 22] = [
    "keyboard_fast",
    "filter_keys_off",
    "hover_fast",
    "webdav_limit",
    "start_recommended_off",
    "settings_ads_off",
    "update_pause_long",
    "find_my_device_off",
    "click_to_do_off",
    "maps_retail_off",
    "telemetry_off",
    "background_apps_off",
    "game_dvr_off",
    "startup_delay_off",
    "menu_delay_off",
    "advertising_id_off",
    "tailored_off",
    "error_reporting_off",
    "delivery_optimization_off",
    "power_throttling_off",
    "network_throttling_off",
    "games_priority",
];

const MM_GAMES: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile\Tasks\Games";

pub fn find(id: &str) -> Option<Tweak> {
    all().into_iter().find(|t| t.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{self, Edit, Ledger, Memory, Target, Value};

    #[test]
    fn every_listed_tweak_is_in_the_catalog() {
        let all = all();
        let lists: [&[&str]; 8] = [
            &RETIRED,
            &REVIEW,
            &ADVANCED,
            &NETWORK,
            &WINDOWS_10,
            &WINDOWS_11,
            &ENTERPRISE,
            &MEDIUM,
        ];
        for id in lists.iter().flat_map(|l| l.iter()) {
            assert!(all.iter().any(|t| t.id == *id), "{id}");
        }
        assert!(REVIEW.iter().all(|id| !ADVANCED.contains(id)));
    }

    #[test]
    fn each_windows_is_offered_its_own_tweaks() {
        let windows = |build: u32, edition: &str| Windows {
            build,
            revision: 0,
            version: String::new(),
            edition: edition.into(),
        };
        let offered = |w: &Windows| -> Vec<&'static str> {
            all()
                .into_iter()
                .filter(|t| t.shows_on(w))
                .map(|t| t.id)
                .collect()
        };
        let home_11 = offered(&windows(26100, "Core"));
        let home_10 = offered(&windows(19045, "Core"));
        let enterprise_11 = offered(&windows(26100, "Enterprise"));
        assert!(home_11.contains(&"classic_context_menu"));
        assert!(!home_10.contains(&"classic_context_menu"));
        assert!(home_10.contains(&"news_interests_off"));
        assert!(!home_11.contains(&"news_interests_off"));
        assert!(!home_11.contains(&"spotlight_off"));
        assert!(enterprise_11.contains(&"spotlight_off"));
        for id in RETIRED {
            for offered in [&home_11, &home_10, &enterprise_11] {
                assert!(!offered.contains(&id), "{id}");
            }
        }
        assert!(home_11.contains(&"show_file_extensions"));
        assert!(home_10.contains(&"show_file_extensions"));
        // The Copilot button is there up to 23H2.
        let home_23h2 = offered(&windows(22631, "Core"));
        for with in [&home_10, &home_23h2] {
            assert!(with.contains(&"copilot_button_off"));
        }
        for without in [&home_11, &enterprise_11] {
            assert!(!without.contains(&"copilot_button_off"));
        }
    }

    /// A tweak that does nothing is not chosen for anyone, and what it did
    /// can still be taken back.
    #[test]
    fn a_retired_tweak_is_in_no_set_and_is_still_undone() {
        for id in RETIRED {
            assert!(!MEDIUM.contains(&id), "{id}");
            let t = find(id).unwrap();
            assert!(!ledger::tweak_changes(&t, false).is_empty(), "{id}");
        }
        for (id, _) in UNTIL {
            assert!(!MEDIUM.contains(&id), "{id}");
        }
    }

    /// Of the values under Windows' task for games only the category
    /// changes anything; the rest of an earlier record is still known.
    #[test]
    fn games_get_priority_by_the_one_value_that_counts() {
        let t = find("games_priority").unwrap();
        let on = ledger::tweak_changes(&t, true);
        assert!(
            matches!(
                &on[..],
                [ledger::Change { target: Target::Registry { name, .. }, value }]
                    if name == "Scheduling Category" && *value == Value::sz("High")
            ),
            "{on:?}"
        );
        assert_eq!(t.ops.len(), 4);
    }

    /// With no value Windows has Game Mode on and, from 11 on, shaking
    /// off: both read as they are, and off is written out, not left to a
    /// default that is on.
    #[test]
    fn a_missing_value_reads_as_windows_takes_it() {
        assert!(game_mode(&Val::Missing) && game_mode(&Val::Dword(1)));
        assert!(!game_mode(&Val::Dword(0)));
        assert!(no_shaking(&Val::Missing, true) && !no_shaking(&Val::Missing, false));
        for eleven in [true, false] {
            assert!(no_shaking(&Val::Dword(1), eleven));
            assert!(!no_shaking(&Val::Dword(0), eleven));
        }
        for id in ["game_mode_on", "aero_shake_off"] {
            let t = find(id).unwrap();
            assert!(t.check.is_some(), "{id}");
            let off = ledger::tweak_changes(&t, false);
            assert_eq!(off[0].value, Value::dword(0), "{id}");
        }
    }

    /// The prompts' settings are read at sign-in.
    #[test]
    fn the_accessibility_prompts_wait_for_signing_in() {
        for id in ["sticky_keys_off", "filter_keys_off"] {
            assert_eq!(find(id).unwrap().restart, Restart::SignOut, "{id}");
        }
    }

    #[test]
    fn recommended_is_safe_and_offered_here() {
        let recommended = recommended();
        assert!(recommended.len() >= 8, "{}", recommended.len());
        for t in &recommended {
            assert_eq!(t.risk, Risk::Safe, "{}", t.id);
            assert!(t.shows() && MEDIUM.contains(&t.id), "{}", t.id);
        }
    }

    /// Explorer's name template is a string: the number written before
    /// left new shortcuts named as they were.
    #[test]
    fn the_shortcut_name_template_is_a_string() {
        let t = find("shortcut_text_off").unwrap();
        assert!(
            matches!(&t.ops[..], [Op::Reg { on: Val::Sz(s), off: Val::Missing, .. }] if s == "\"%s.lnk\""),
            "{:?}",
            t.ops
        );
    }

    /// Off with nothing recorded is Windows' default, no value: the 1
    /// written before turned Storage Sense on.
    #[test]
    fn storage_sense_off_never_turns_it_on() {
        let t = find("storage_sense_off").unwrap();
        assert!(
            matches!(
                &t.ops[..],
                [Op::Reg {
                    on: Val::Dword(0),
                    off: Val::Missing,
                    ..
                }]
            ),
            "{:?}",
            t.ops
        );
    }

    /// Undo makes the plan that was active the active one again: it made
    /// Balanced active, whatever was there.
    #[test]
    fn ultimate_performance_gives_back_the_plan_that_was_active() {
        let dir = tempfile::tempdir().unwrap();
        let high = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
        let mut sys = Memory::default();
        sys.state
            .insert(Target::PowerPlan, Value::Plan { guid: high.into() });
        let t = find("power_ultimate").unwrap();
        let source = ledger::tweak_source(t.id);
        let mut book = Ledger::open(dir.path(), &sys).unwrap();
        let on = Edit::Apply {
            source: source.clone(),
            changes: ledger::tweak_changes(&t, true),
        };
        assert!(book.edit(&mut sys, &[on]).is_empty());
        let made = Value::Plan {
            guid: super::super::PLAN.into(),
        };
        assert_eq!(sys.state[&Target::PowerPlan], made);
        assert!(book.edit(&mut sys, &[Edit::Undo { source }]).is_empty());
        assert_eq!(
            sys.state[&Target::PowerPlan],
            Value::Plan { guid: high.into() }
        );
    }
}
