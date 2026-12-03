//! Every tweak: the well-known ones from Windows tuning tools, written out
//! as the values they change.

use super::{Group, Hive, Op, Restart, Start, Tweak, Val};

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
const PERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const MM: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile";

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
    }
}

/// The active power plan's GUID, lowercase.
fn active_plan() -> Option<String> {
    let out = super::sys::output(&["powercfg", "/getactivescheme"])?;
    let start = out.find(": ")? + 2;
    Some(out[start..start + 36].to_lowercase())
}

/// The Ultimate Performance plan's GUID (Windows' template).
pub const ULTIMATE: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";

fn ultimate_on() -> Option<bool> {
    Some(active_plan()? == ULTIMATE)
}

fn hibernate_off() -> Option<bool> {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    Some(!std::path::Path::new(&format!(r"{drive}\hiberfil.sys")).exists())
}

pub fn all() -> Vec<Tweak> {
    use Group::*;
    use Restart::*;
    vec![
        // ── Games and performance ───────────────────────────────────────
        t(
            "game_mode_on",
            Gaming,
            "Game Mode",
            "Windows puts the game first: fewer background tasks and updates while you play.",
            None,
            vec![
                u(r"Software\Microsoft\GameBar", "AutoGameModeEnabled", 1, 1),
                m(r"SOFTWARE\Microsoft\GameBar", "AllowAutoGameMode", 1),
            ],
        ),
        t(
            "game_dvr_off",
            Gaming,
            "Turn off Xbox Game Bar recording",
            "Stops Windows recording games in the background (Game DVR). VANTA records instead, on the graphics card.",
            None,
            vec![
                u(r"System\GameConfigStore", "GameDVR_Enabled", 0, 1),
                u(r"Software\Microsoft\Windows\CurrentVersion\GameDVR", "AppCaptureEnabled", 0, 1),
                m(r"SOFTWARE\Policies\Microsoft\Windows\GameDVR", "AllowGameDVR", 0),
            ],
        ),
        Tweak {
            check: Some(ultimate_on),
            ..t(
                "power_ultimate",
                Gaming,
                "Ultimate Performance power plan",
                "The processor never slows down to save power. Uses more electricity; best for desktops.",
                None,
                vec![Op::Cmd {
                    on: &["cmd", "/c", "powercfg -duplicatescheme e9a42b02-d5df-448d-aa00-03f14749eb61 e9a42b02-d5df-448d-aa00-03f14749eb61 >nul 2>&1 & powercfg -setactive e9a42b02-d5df-448d-aa00-03f14749eb61"],
                    off: &["powercfg", "-setactive", "SCHEME_BALANCED"],
                }],
            )
        },
        t(
            "fse_off",
            Gaming,
            "Turn off full-screen optimizations",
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
            vec![m2(r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode", 2, 1)],
        ),
        t(
            "games_priority",
            Gaming,
            "Games get priority",
            "Games get a higher share of the processor and graphics card than other programs.",
            None,
            vec![
                m2(MM_GAMES, "GPU Priority", 8, 8),
                m2(MM_GAMES, "Priority", 6, 2),
                reg(
                    Hive::Machine,
                    MM_GAMES,
                    "Scheduling Category",
                    Val::Sz("High".into()),
                    Val::Sz("Medium".into()),
                ),
                reg(
                    Hive::Machine,
                    MM_GAMES,
                    "SFIO Priority",
                    Val::Sz("High".into()),
                    Val::Sz("Normal".into()),
                ),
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
            None,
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
            "transparency_off",
            Gaming,
            "Turn off transparency effects",
            "Windows draws its taskbar and menus without see-through effects: a little lighter on the graphics card.",
            None,
            vec![u(PERS, "EnableTransparency", 0, 1)],
        ),
        t(
            "background_apps_off",
            Gaming,
            "No apps in the background",
            "Store apps stop running in the background when you aren't using them.",
            None,
            vec![u(
                r"Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications",
                "GlobalUserDisabled",
                1,
                0,
            )],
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
                m(
                    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\DataCollection",
                    "AllowTelemetry",
                    0,
                ),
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
            ],
        ),
        t(
            "language_list_off",
            Privacy,
            "Keep your language list to yourself",
            "Websites can no longer read the list of languages you use.",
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
                m2(r"SOFTWARE\Microsoft\Windows\Windows Error Reporting", "Disabled", 1, 0),
                svc("WerSvc", Start::Disabled, Start::Manual),
            ],
        ),
        t(
            "copilot_off",
            Privacy,
            "Turn off Copilot",
            "Removes Windows Copilot, Microsoft's assistant.",
            Explorer,
            vec![
                u_new(r"Software\Policies\Microsoft\Windows\WindowsCopilot", "TurnOffWindowsCopilot", 1),
                m(r"SOFTWARE\Policies\Microsoft\Windows\WindowsCopilot", "TurnOffWindowsCopilot", 1),
                u(ADV, "ShowCopilotButton", 0, 1),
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
            "Explorer opens on your drives instead of Quick access.",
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
            vec![u_new(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\NamingTemplates",
                "ShortcutNameTemplate",
                0,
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
        t(
            "aero_shake_off",
            Files,
            "Turn off shake to minimise",
            "Shaking a window by its title no longer minimises all the others.",
            None,
            vec![u_new(ADV, "DisallowShaking", 1)],
        ),
        t(
            "long_paths_on",
            Files,
            "Allow long paths",
            "Programs can use file paths longer than 260 characters.",
            None,
            vec![m2(r"SYSTEM\CurrentControlSet\Control\FileSystem", "LongPathsEnabled", 1, 0)],
        ),
        t(
            "dark_mode",
            Files,
            "Dark mode",
            "Windows and apps use their dark look.",
            None,
            vec![u(PERS, "AppsUseLightTheme", 0, 1), u(PERS, "SystemUsesLightTheme", 0, 1)],
        ),
        // ── Taskbar and Start ───────────────────────────────────────────
        t(
            "start_ads_off",
            Taskbar,
            "No ads or suggestions",
            "Start, the lock screen and Settings stop suggesting apps and showing tips, and stop installing suggested apps.",
            Explorer,
            vec![
                u(CDM, "SystemPaneSuggestionsEnabled", 0, 1),
                u(CDM, "SilentInstalledAppsEnabled", 0, 1),
                u(CDM, "SoftLandingEnabled", 0, 1),
                u(CDM, "SubscribedContent-338388Enabled", 0, 1),
                u(CDM, "SubscribedContent-338389Enabled", 0, 1),
                u(CDM, "SubscribedContent-353694Enabled", 0, 1),
                u(CDM, "SubscribedContent-353696Enabled", 0, 1),
                u(CDM, "RotatingLockScreenOverlayEnabled", 0, 1),
                m(r"SOFTWARE\Policies\Microsoft\Windows\CloudContent", "DisableWindowsConsumerFeatures", 1),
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
                u(ADV, "TaskbarDa", 0, 1),
                m(r"SOFTWARE\Policies\Microsoft\Dsh", "AllowNewsAndInterests", 0),
            ],
        ),
        t(
            "search_box_off",
            Taskbar,
            "Hide the search box",
            "The taskbar shows no search box (search still works from Start).",
            Explorer,
            vec![u(r"Software\Microsoft\Windows\CurrentVersion\Search", "SearchboxTaskbarMode", 0, 1)],
        ),
        t(
            "task_view_off",
            Taskbar,
            "Hide Task View",
            "Removes the Task View button (Win+Tab still works).",
            Explorer,
            vec![u(ADV, "ShowTaskViewButton", 0, 1)],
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
            "small_taskbar",
            Taskbar,
            "Small taskbar (Windows 10)",
            "A thinner taskbar with smaller icons: more room on the screen.",
            Explorer,
            vec![u(ADV, "TaskbarSmallIcons", 1, 0)],
        ),
        t(
            "clock_seconds",
            Taskbar,
            "Seconds on the clock",
            "The taskbar clock shows seconds.",
            Explorer,
            vec![u(ADV, "ShowSecondsInSystemClock", 1, 0)],
        ),
        t(
            "taskbar_left",
            Taskbar,
            "Taskbar icons on the left (Windows 11)",
            "Start and the icons sit on the left, as in Windows 10.",
            Explorer,
            vec![u(ADV, "TaskbarAl", 0, 1)],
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
            vec![u(
                r"Software\Microsoft\Windows\CurrentVersion\StorageSense\Parameters\StoragePolicy",
                "01",
                0,
                1,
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
            None,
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
            None,
            vec![reg(
                Hive::DefaultUser,
                r"Control Panel\Keyboard",
                "InitialKeyboardIndicators",
                Val::Sz("2".into()),
                Val::Sz("0".into()),
            )],
        ),
        t(
            "verbose_status",
            System,
            "Detailed start-up messages",
            "Start-up and shut-down say what Windows is doing instead of \"Please wait\".",
            None,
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
            "Turn off Fast Startup",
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
            "Shutting down no longer waits on programs that stopped responding.",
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
            None,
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
            "Windows open, close and minimise at once, without zooming: the desktop feels quicker.",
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
            "taskbar_labels",
            Taskbar,
            "App names on the taskbar (Windows 10)",
            "Each open window gets its own button with its name, instead of one icon per app.",
            Explorer,
            vec![u(ADV, "TaskbarGlomLevel", 2, 0)],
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
            "toggle_keys_off",
            System,
            "Turn off the Toggle Keys shortcut",
            "Holding Num Lock for five seconds no longer turns on Toggle Keys in the middle of a game.",
            None,
            vec![reg(
                Hive::User,
                r"Control Panel\Accessibility\ToggleKeys",
                "Flags",
                Val::Sz("58".into()),
                Val::Sz("62".into()),
            )],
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
            "Hide Start's Recommended section (Windows 11)",
            "Start shows your pinned apps only, without recent files and suggestions under them.",
            Explorer,
            vec![m(
                r"SOFTWARE\Policies\Microsoft\Windows\Explorer",
                "HideRecommendedSection",
                1,
            )],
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
            "Windows Update's pause can be stretched far beyond five weeks; updates still install when you resume.",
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
            "The AI actions that read what is on the screen are turned off.",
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
    ]
}

/// The middle level of the Tweaks page: proven, safe changes for speed and
/// privacy, chosen together in one go (each one still shows in the full
/// list and can be turned off on its own).
pub const MEDIUM: [&str; 25] = [
    "foreground_boost",
    "svchost_grouping",
    "keyboard_fast",
    "toggle_keys_off",
    "hover_fast",
    "webdav_limit",
    "start_recommended_off",
    "settings_ads_off",
    "update_pause_long",
    "find_my_device_off",
    "diagtrack_logger_off",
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
