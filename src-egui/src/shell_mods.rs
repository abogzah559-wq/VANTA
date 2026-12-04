//! Windows 11 shell add-ons: VANTA's engine (`vanta_shell.dll`) loaded into
//! Explorer restyles its XAML from rules. Each add-on here is a set of
//! rules written for VANTA; the chosen ones are joined and handed to the
//! engine, which applies them live (and clears them when turned off).

use serde::{Deserialize, Serialize};

/// What is turned on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mods {
    /// The taskbar's theme: "" (Windows' own) or a theme's id.
    pub taskbar_theme: String,
    /// The Start button is gone from the taskbar.
    pub hide_start: bool,
    /// The clock's look: "" (Windows' own) or a style's id.
    pub clock_style: String,
    /// The time's and the date's colours ("" = Windows' own).
    pub time_color: String,
    pub date_color: String,
    /// The weather on the taskbar: its look.
    pub weather_style: String,
}

impl Mods {
    pub fn any(&self) -> bool {
        !self.taskbar_theme.is_empty()
            || self.hide_start
            || !self.clock_style.is_empty()
            || !self.time_color.is_empty()
            || !self.date_color.is_empty()
            || !self.weather_style.is_empty()
    }
}

/// The clock's styles: id and name.
pub const CLOCK_STYLES: &[(&str, &str)] = &[
    ("", "Windows"),
    ("bold", "Bold"),
    ("big", "Big time"),
    ("time", "Time only"),
    ("light", "Light and airy"),
];

/// The weather's styles: id and name.
pub const WEATHER_STYLES: &[(&str, &str)] = &[
    ("", "Windows"),
    ("soft", "Soft"),
    ("icon", "Icon only"),
    ("text", "Text only"),
    ("hidden", "Hidden"),
];

/// The colours offered for the clock.
pub const COLOURS: &[(&str, &str)] = &[
    ("", "Windows"),
    ("#FFFFFFFF", "White"),
    ("#FF60CDFF", "Blue"),
    ("#FF9F8CFF", "Violet"),
    ("#FF6CE5A8", "Green"),
    ("#FFFFB259", "Orange"),
    ("#FFFF7AA8", "Pink"),
    ("#FFFFD966", "Gold"),
];

const TIME: &str = "TextBlock#TimeInnerTextBlock";
const DATE: &str = "TextBlock#DateInnerTextBlock";
const WEATHER: &str = "AugmentedEntryPointButton > TextBlock";

/// The rules of the clock's and the weather's looks and colours.
fn clock_rules(m: &Mods) -> String {
    let mut r = String::new();
    let mut add = |sel: &str, prop: &str, value: &str| {
        r.push_str(&format!("{sel} | {prop}={value}\n"));
    };
    match m.clock_style.as_str() {
        "bold" => {
            add(TIME, "FontWeight", "SemiBold");
            add(TIME, "FontSize", "13");
            add(DATE, "FontSize", "11");
        }
        "big" => {
            add(TIME, "FontWeight", "SemiBold");
            add(TIME, "FontSize", "17");
            add(DATE, "FontSize", "10");
        }
        "time" => {
            add(TIME, "FontWeight", "SemiBold");
            add(TIME, "FontSize", "15");
            add(DATE, "Visibility", "Collapsed");
        }
        "light" => {
            add(TIME, "FontWeight", "Light");
            add(TIME, "FontSize", "14");
            add(DATE, "FontWeight", "Light");
            add(DATE, "Opacity", "0.7");
        }
        _ => {}
    }
    if !m.time_color.is_empty() {
        add(TIME, "Foreground", &m.time_color);
    }
    if !m.date_color.is_empty() {
        add(DATE, "Foreground", &m.date_color);
    }
    // The weather's words carry their own colour and size, so only how
    // much of it shows can change.
    match m.weather_style.as_str() {
        "soft" => add(WEATHER, "Opacity", "0.55"),
        "icon" => add(WEATHER, "Visibility", "Collapsed"),
        "text" => {
            add(
                "AugmentedEntryPointButton > Image",
                "Visibility",
                "Collapsed",
            );
            add(
                "AugmentedEntryPointButton > AnimatedVisualPlayer",
                "Visibility",
                "Collapsed",
            );
        }
        "hidden" => add(
            "Taskbar.AugmentedEntryPointButton",
            "Visibility",
            "Collapsed",
        ),
        _ => {}
    }
    r
}

/// The taskbar themes: id and name.
pub const TASKBAR_THEMES: &[(&str, &str)] = &[
    ("", "Windows"),
    ("clear", "Clear"),
    ("pills", "Pills"),
    ("midnight", "Midnight"),
    ("frosted", "Frosted"),
    ("outline", "Outline"),
];

/// The rules of a taskbar theme.
fn taskbar_rules(theme: &str) -> &'static str {
    match theme {
        "clear" => concat!(
            "Taskbar.TaskbarBackground > Rectangle#BackgroundFill | Fill=Transparent\n",
            "Taskbar.TaskbarBackground > Rectangle#BackgroundStroke | Visibility=Collapsed\n",
        ),
        "pills" => concat!(
            "Taskbar.TaskbarBackground > Rectangle#BackgroundFill | Fill=Transparent\n",
            "Taskbar.TaskbarBackground > Rectangle#BackgroundStroke | Visibility=Collapsed\n",
            "TaskListButton > Border#BackgroundElement | CornerRadius=12\n",
            "TaskListButton > Border#BackgroundElement | Background=#26FFFFFF\n",
            "TaskListButton > Border#BackgroundElement | Margin=2,4,2,4\n",
            "TaskListButton > Rectangle#RunningIndicator | Fill=#FF60CDFF\n",
            "ExperienceToggleButton > Border#BackgroundElement | CornerRadius=12\n",
        ),
        "midnight" => concat!(
            "Taskbar.TaskbarBackground > Rectangle#BackgroundFill | Fill=#FF000000\n",
            "Taskbar.TaskbarBackground > Rectangle#BackgroundStroke | Visibility=Collapsed\n",
            "TaskListButton > Rectangle#RunningIndicator | Fill=#FFFFFFFF\n",
        ),
        "frosted" => concat!(
            "Taskbar.TaskbarBackground > Rectangle#BackgroundFill | Fill=#40FFFFFF\n",
            "Taskbar.TaskbarBackground > Rectangle#BackgroundStroke | Fill=#30FFFFFF\n",
            "TaskListButton > Border#BackgroundElement | CornerRadius=8\n",
        ),
        "outline" => concat!(
            "Taskbar.TaskbarBackground > Rectangle#BackgroundFill | Fill=#E0101014\n",
            "Taskbar.TaskbarBackground > Rectangle#BackgroundStroke | Fill=#FF60CDFF\n",
            "TaskListButton > Border#BackgroundElement | CornerRadius=6\n",
            "TaskListButton > Border#BackgroundElement | BorderThickness=1\n",
            "TaskListButton > Border#BackgroundElement | BorderBrush=#40FFFFFF\n",
            "TaskListButton > Rectangle#RunningIndicator | Fill=#FF60CDFF\n",
        ),
        _ => "",
    }
}

/// What shows behind the taskbar's XAML for a theme: the desktop (clear),
/// frosted glass (acrylic), or Windows' own.
fn window_effect(theme: &str) -> &'static str {
    match theme {
        "clear" | "pills" => "clear",
        "frosted" => "acrylic",
        _ => "normal",
    }
}

/// Every rule the chosen add-ons need, one per line.
pub fn rules(m: &Mods) -> String {
    let mut out = String::new();
    out.push_str(taskbar_rules(&m.taskbar_theme));
    if m.hide_start {
        out.push_str("Taskbar.ExperienceToggleButton#LaunchListButton | Width=0\n");
    }
    out.push_str(&clock_rules(m));
    out
}

fn path() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join("shell-mods.json"))
}

pub fn load() -> Mods {
    path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(m: &Mods) {
    if let Some(p) = path() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec_pretty(m) {
            let _ = std::fs::write(p, b);
        }
    }
}

/// Saves the add-ons and has the engine apply them (loading it into
/// Explorer first when needed).
pub fn set(m: &Mods) {
    save(m);
    push(m);
}

/// On VANTA's start: what was chosen before, applied again.
pub fn start() {
    #[cfg(windows)]
    crate::shell_guard::start(vanta_shell::host::explorer_pid());
    let m = load();
    if m.any() {
        push(&m);
    }
}

/// Another try after the safety breaker stopped the add-ons.
pub fn retry() {
    crate::shell_guard::retry();
    push(&load());
}

/// Hands the engine what is chosen, or nothing at all while it may not run
/// (a Windows build it wasn't tried on, or the breaker tripped): the choice
/// itself stays saved for when it may.
fn push(m: &Mods) {
    let (rules, any, effect) = if crate::shell_guard::allowed().is_ok() {
        (rules(m), m.any(), window_effect(&m.taskbar_theme))
    } else {
        (String::new(), false, "normal")
    };
    #[cfg(windows)]
    vanta_shell::host::set_style(effect);
    #[cfg(not(windows))]
    let _ = effect;
    std::thread::spawn(move || apply(&rules, any));
}

#[cfg(windows)]
fn write_rules(rules: &str) {
    use winreg::enums::HKEY_CURRENT_USER;
    if let Ok((k, _)) = winreg::RegKey::predef(HKEY_CURRENT_USER).create_subkey(vanta_shell::KEY) {
        let _ = k.set_value("Rules", &rules.to_owned());
    }
}

#[cfg(windows)]
fn log(line: &str) {
    if let Some(dir) = crate::windows::aesthetics_page::data_dir() {
        tzt_core::debug::append_debug_log(&dir, &format!("shell add-ons: {line}"));
    }
}

#[cfg(windows)]
mod live {
    //! The engine's life in Explorer: loaded once per Explorer, and watched.
    use super::{engine_copy, log, write_rules};
    use crate::shell_guard;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::Duration;

    /// The Explorer the engine is in (0: none).
    static LOADED_IN: AtomicU32 = AtomicU32::new(0);
    static WATCH: AtomicBool = AtomicBool::new(false);
    /// Something is chosen, so the engine is wanted.
    static ON: AtomicBool = AtomicBool::new(false);
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn load_now() {
        let _one = ONE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(pid) = vanta_shell::host::explorer_pid() else {
            return;
        };
        if LOADED_IN.load(Ordering::Relaxed) == pid {
            vanta_shell::host::refresh();
            return;
        }
        // Never into an Explorer the breaker or the build gate rules out.
        if shell_guard::allowed().is_err() {
            return;
        }
        let Some(dll) = engine_copy() else {
            return;
        };
        match vanta_shell::host::inject(&dll) {
            Ok(p) => {
                LOADED_IN.store(p, Ordering::Relaxed);
                shell_guard::loaded(p);
                vanta_shell::host::refresh();
            }
            Err(e) => log(&e),
        }
    }

    /// The breaker tripped: the add-ons are off (the choice stays saved),
    /// and the user is told once.
    fn trip() {
        ON.store(false, Ordering::Relaxed);
        write_rules("");
        vanta_shell::host::set_style("normal");
        log(&format!(
            "stopped: Explorer ended within {} seconds of the engine being loaded, {} times in a row",
            shell_guard::WINDOW_SECS,
            shell_guard::LIMIT
        ));
        crate::capture_link::show_notice(
            crate::i18n::tr("Taskbar add-ons were stopped to protect Windows"),
            crate::i18n::tr("Open Aesthetics to try again"),
            crate::capture_link::Notice::Problem,
        );
    }

    pub(super) fn apply(rules: &str, any: bool) {
        write_rules(rules);
        ON.store(any, Ordering::Relaxed);
        if any || LOADED_IN.load(Ordering::Relaxed) != 0 {
            load_now();
        }
        // A new Explorer (restarted, or after a crash) gets the engine
        // again, unless it keeps dying with it.
        if any && !WATCH.swap(true, Ordering::AcqRel) {
            std::thread::spawn(|| loop {
                std::thread::sleep(Duration::from_secs(3));
                let now = vanta_shell::host::explorer_pid().unwrap_or(0);
                let loaded = LOADED_IN.load(Ordering::Relaxed);
                if loaded != 0 {
                    if now == loaded {
                        shell_guard::alive();
                    } else {
                        // The Explorer with the engine is gone.
                        LOADED_IN.store(0, Ordering::Relaxed);
                        if shell_guard::gone() {
                            trip();
                            continue;
                        }
                    }
                }
                if !ON.load(Ordering::Relaxed) {
                    continue;
                }
                if now != 0 && now != LOADED_IN.load(Ordering::Relaxed) {
                    // Its taskbar is built a moment after it starts.
                    std::thread::sleep(Duration::from_secs(4));
                    load_now();
                }
            });
        }
    }
}

#[cfg(windows)]
use live::apply;

#[cfg(not(windows))]
fn apply(_rules: &str, _any: bool) {}
/// The engine as Explorer loads it: a copy of the installed one, named by
/// its size and date (Explorer keeps a loaded copy open for its life, so
/// an update of VANTA writes a new copy instead).
#[cfg(windows)]
fn engine_copy() -> Option<std::path::PathBuf> {
    let src = std::env::current_exe()
        .ok()?
        .with_file_name("vanta_shell.dll");
    let meta = std::fs::metadata(&src).ok()?;
    let stamp = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("VANTA")
        .join("shell");
    std::fs::create_dir_all(&dir).ok()?;
    let dst = dir.join(format!("vanta_shell-{}-{stamp}.dll", meta.len()));
    if !dst.exists() {
        std::fs::copy(&src, &dst).ok()?;
    }
    Some(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_has_rules_but_windows() {
        for (id, _) in TASKBAR_THEMES {
            assert_eq!(taskbar_rules(id).is_empty(), id.is_empty(), "{id}");
        }
        let m = Mods {
            taskbar_theme: "pills".into(),
            hide_start: true,
            clock_style: "big".into(),
            time_color: "#FF60CDFF".into(),
            weather_style: "icon".into(),
            ..Mods::default()
        };
        let r = rules(&m);
        assert!(r.contains("LaunchListButton | Width=0"));
        assert!(r.lines().all(|l| l.contains(" | ")));
        assert!(r.contains("TimeInnerTextBlock | Foreground=#FF60CDFF"));
        assert!(r.contains("AugmentedEntryPointButton > TextBlock | Visibility=Collapsed"));
    }
}
