//! Windows 11 shell add-ons: VANTA's engine (`vanta_shell.dll`) loaded into
//! Explorer restyles its XAML from rules. Each add-on here is a set of
//! rules written for VANTA; the chosen ones are joined and handed to the
//! engine, which applies them live (and clears them when turned off).

use crate::glass::Glass;
use crate::lock_ext::LockSafe;
use crate::taskbar_look::{self, TaskbarLook};
use serde::{Deserialize, Serialize};

/// What is turned on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mods {
    /// The taskbar's theme: "" (Windows' own), a ready-made theme's id, or
    /// "custom" once its parts were changed. Only a name: what is applied
    /// is `taskbar`.
    pub taskbar_theme: String,
    /// The taskbar's parts (`taskbar_look`).
    pub taskbar: TaskbarLook,
    /// The Start button is gone from the taskbar.
    pub hide_start: bool,
    /// The clock's look: "" (Windows' own) or a style's id.
    pub clock_style: String,
    /// The time's and the date's colours ("" = Windows' own).
    pub time_color: String,
    pub date_color: String,
    /// The weather on the taskbar: its look.
    pub weather_style: String,
    /// The apps' icons on the taskbar: "" (Windows' own size), "small" or
    /// "large".
    pub icon_size: String,
    /// The room between them: "" (Windows' own), "tight" or "wide".
    pub spacing: String,
    /// An app's icon grows while the pointer is over it, as on a dock.
    pub dock_hover: bool,
    /// The Start menu's look: "" (Windows' own) or a theme's id.
    pub start_theme: String,
    /// Quick settings' look: "" (Windows' own) or a theme's id.
    pub panel_theme: String,
    /// File Explorer's bars: "" (Windows' own) or a look's id.
    pub files_theme: String,
    /// The Settings app's background: "" (Windows' own) or a look's id.
    pub settings_theme: String,
    /// The glass the "glass" looks of the four above are made of.
    pub glass: Glass,
}

impl Mods {
    /// Takes a ready-made taskbar theme: its parts and its name. An id that
    /// is no theme changes nothing.
    pub fn set_theme(&mut self, id: &str) {
        if let Some(parts) = taskbar_look::theme(id) {
            self.taskbar = parts;
            self.taskbar_theme = id.to_owned();
        }
    }

    /// After the taskbar's parts were changed by hand: the name follows
    /// (a theme's own id when they are its parts again, else "custom").
    pub fn name_theme(&mut self) {
        self.taskbar_theme = taskbar_look::theme_of(&self.taskbar).to_owned();
    }

    /// What a file from before the parts existed held: only a theme's name.
    fn with_parts(mut self) -> Mods {
        if !self.taskbar.any() && !self.taskbar_theme.is_empty() {
            match taskbar_look::theme(&self.taskbar_theme) {
                Some(parts) => self.taskbar = parts,
                None => self.taskbar_theme.clear(),
            }
        }
        self
    }

    pub fn any(&self) -> bool {
        self.taskbar.any()
            || self.hide_start
            || !self.clock_style.is_empty()
            || !self.time_color.is_empty()
            || !self.date_color.is_empty()
            || !self.weather_style.is_empty()
            || !self.icon_size.is_empty()
            || !self.spacing.is_empty()
            || self.dock_hover
            || !self.files_theme.is_empty()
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

/// The rules of the clock's look and colours.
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
    r
}

/// The rules of the weather's look. Its words carry their own colour and
/// size, so only how much of it shows can change.
fn weather_rules(m: &Mods) -> String {
    let mut r = String::new();
    let mut add = |sel: &str, prop: &str, value: &str| {
        r.push_str(&format!("{sel} | {prop}={value}\n"));
    };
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
pub use crate::taskbar_look::THEMES as TASKBAR_THEMES;

/// The rules of the taskbar's parts. A debug build can add one that matches
/// nothing (`TZT_RIG_FAKE_RULE`), to see how that is shown.
fn theme_rules(m: &Mods) -> String {
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut r = m.taskbar.rules();
    #[cfg(debug_assertions)]
    if !r.is_empty() && std::env::var_os("TZT_RIG_FAKE_RULE").is_some() {
        r.push_str("Taskbar.NoSuchElement#Nope | Opacity=0.5\n");
    }
    r
}

/// The sizes of the apps' icons on the taskbar: id and name.
pub const ICON_SIZES: &[(&str, &str)] = &[("", "Windows"), ("small", "Small"), ("large", "Large")];

/// The room between the apps' icons: id and name.
pub const SPACINGS: &[(&str, &str)] = &[("", "Windows"), ("tight", "Tight"), ("wide", "Wide")];

/// The icons' size and the room between them. The room is a margin round
/// each button, so a button showing its window's name keeps its width.
fn icon_rules(m: &Mods) -> String {
    let mut out = String::new();
    let size = match m.icon_size.as_str() {
        "small" => 18,
        "large" => 32,
        _ => 0,
    };
    if size > 0 {
        out.push_str(&format!(
            "TaskListButton > Image#Icon | Width={size}\nTaskListButton > Image#Icon | Height={size}\n"
        ));
    }
    match m.spacing.as_str() {
        "tight" => out.push_str("Taskbar.TaskListButton | Margin=-3,0,-3,0\n"),
        "wide" => out.push_str("Taskbar.TaskListButton | Margin=6,0,6,0\n"),
        _ => {}
    }
    if m.dock_hover {
        // As far as the taskbar's height leaves room for the icon's size.
        let grow = match m.icon_size.as_str() {
            "small" => "1.4",
            "large" => "1.2",
            _ => "1.3",
        };
        out.push_str(&format!(
            "TaskListButton > Image#Icon | HoverScale={grow}\n"
        ));
    }
    out
}

/// The Start menu's themes: id and name.
pub const START_THEMES: &[(&str, &str)] = &[
    ("", "Windows"),
    ("clear", "Clear"),
    ("glass", "Glass"),
    ("midnight", "Midnight"),
];

/// The rules of a Start menu theme, for the engine in the Start menu's own
/// process (`shell_hosts`): what the menu is laid on, from see-through to
/// solid black.
pub fn start_menu_rules(theme: &str, glass: Glass) -> String {
    let under = match theme {
        "clear" => "#33000000".to_owned(),
        "glass" => glass.brush(),
        "midnight" => "#FF000000".to_owned(),
        _ => return String::new(),
    };
    let mut out = format!(
        "Border#AcrylicBorder | Background={under}\n\
         Border#AcrylicOverlay | Background=Transparent\n"
    );
    if theme == "glass" && glass.edge {
        out.push_str(&edge_rules("Border#AcrylicBorder", glass));
    }
    out
}

/// The thin bright line round a pane of glass.
fn edge_rules(selector: &str, glass: Glass) -> String {
    format!(
        "{selector} | BorderBrush={}\n{selector} | BorderThickness=1\n",
        glass.edge_brush()
    )
}

/// Quick settings' themes: id and name.
pub const PANEL_THEMES: &[(&str, &str)] = &[
    ("", "Windows"),
    ("glass", "Glass"),
    ("midnight", "Midnight"),
];

/// The rules of a quick settings theme, for the engine in that panel's own
/// process (`shell_hosts`): the three layers the panel is laid on. (Under
/// them is the window's own dark acrylic, which no rule reaches: nothing
/// lighter than Windows' look can be had.)
pub fn panel_rules(theme: &str, glass: Glass) -> String {
    let under = match theme {
        "glass" => glass.brush(),
        "midnight" => "#FF000000".to_owned(),
        _ => return String::new(),
    };
    let mut out = format!(
        "Grid#L1Grid >> Border | Background=Transparent\n\
         Grid#FooterGrid | Background=Transparent\n\
         Border#RootGridBorder | Background={under}\n"
    );
    if theme == "glass" && glass.edge {
        out.push_str(&edge_rules("Border#RootGridBorder", glass));
    }
    out
}

/// The Settings app's looks: id and name.
pub const SETTINGS_THEMES: &[(&str, &str)] = &[
    ("", "Windows"),
    ("glass", "Glass"),
    ("midnight", "Midnight"),
    ("accent", "Accent colour"),
];

/// The rules of a Settings look, for the engine in the Settings app's own
/// process (`shell_hosts`): what its pages are laid on, solid black or a
/// wash of the accent colour over the window's own material.
pub fn settings_rules(theme: &str, glass: Glass) -> String {
    let under = match theme {
        "glass" => glass.brush(),
        "midnight" => "#FF000000".to_owned(),
        "accent" => {
            let [r, g, b] = crate::window_look::accent_colour();
            format!("#38{r:02X}{g:02X}{b:02X}")
        }
        _ => return String::new(),
    };
    format!("Grid#RootPageGrid | Background={under}\n")
}

/// File Explorer's looks: id and name.
pub const FILES_THEMES: &[(&str, &str)] = &[
    ("", "Windows"),
    ("seamless", "Seamless"),
    ("glass", "Glass"),
    ("accent", "Accent colour"),
];

/// The rules of a File Explorer look: its three bars (tabs, address,
/// commands) as one surface with the window's own material showing through,
/// or the same with a wash of the accent colour.
pub fn files_rules(theme: &str, glass: Glass) -> String {
    let wash = match theme {
        "seamless" => "Transparent".to_owned(),
        // The bars lie on the window's own material already (a folder
        // window's XAML can't reach behind the window): the glass adds its
        // tint and its dimming to that.
        "glass" => glass.wash(),
        "accent" => {
            let [r, g, b] = crate::window_look::accent_colour();
            format!("#38{r:02X}{g:02X}{b:02X}")
        }
        _ => return String::new(),
    };
    format!(
        "Grid#TabContainerGrid | Background={wash}\n\
         Grid#NavigationBarControlGrid | Background={wash}\n\
         FileExplorerExtensions.CommandBarControl_Wave1 >> Grid | Background={wash}\n\
         CommandBar#FileExplorerCommandBar | Background=Transparent\n\
         CommandBar#FileExplorerSecondaryCommandBar | Background=Transparent\n"
    )
}

fn start_rules(m: &Mods) -> &'static str {
    if m.hide_start {
        "Taskbar.ExperienceToggleButton#LaunchListButton | Width=0\n"
    } else {
        ""
    }
}

/// The width (in the taskbar's own units) VANTA's clock covers Windows'
/// with; 0 when it doesn't.
static COVER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// VANTA draws the clock itself (`taskbar_clock`): Windows' own becomes
/// invisible and as wide as VANTA's, so the taskbar keeps that room free
/// and a click there still opens Windows' calendar. `None` gives the
/// clock back.
pub fn cover_clock(width: Option<u32>) {
    let width = width.unwrap_or(0);
    if COVER.swap(width, std::sync::atomic::Ordering::Relaxed) != width {
        push(&load());
    }
}

/// The width VANTA's weather covers Windows' with; 0 when it doesn't.
static COVER_WEATHER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// VANTA draws the weather itself where Windows' own sits: Windows' becomes
/// invisible and as wide as VANTA's, and a click there still opens Windows'
/// widgets. `None` gives Windows' weather back.
pub fn cover_weather(width: Option<u32>) {
    let width = width.unwrap_or(0);
    if COVER_WEATHER.swap(width, std::sync::atomic::Ordering::Relaxed) != width {
        push(&load());
    }
}

/// On VANTA's way out: Windows' own clock and weather show again, since
/// VANTA's go with it. Done before this returns.
pub fn leave() {
    // File Explorer's look goes with VANTA: a window opened afterwards
    // couldn't be given it, and some with it beside some without is worse
    // than none.
    #[cfg(windows)]
    if !load().files_theme.is_empty() && crate::shell_guard::allowed().is_ok() {
        live::files_off();
    }
    // So does the Settings app's: it is a new process each time it is
    // opened, and one opened without VANTA would be plain beside this one.
    if !load().settings_theme.is_empty() {
        crate::shell_hosts::set_rules(crate::shell_hosts::Host::Settings, "");
    }
    let clock = COVER.swap(0, std::sync::atomic::Ordering::Relaxed) > 0;
    let weather = COVER_WEATHER.swap(0, std::sync::atomic::Ordering::Relaxed) > 0;
    if (clock || weather) && crate::shell_guard::allowed().is_ok() {
        let m = load();
        apply(&rules(&m), &files_rules(&m.files_theme, m.glass), m.any());
    }
}

/// Windows' clock as a whole. (The panel inside it gets its width set by
/// Windows again every minute, so the room is asked for here.)
const CLOCK_BOX: &str = "SystemTray.DateTimeIconContent";

/// The rules that make room for VANTA's clock.
fn cover_rules(width: u32) -> String {
    format!("{CLOCK_BOX} | Opacity=0\n{CLOCK_BOX} | Width={width}\n")
}

/// Windows' weather (the widgets' button) as a whole.
const WEATHER_BOX: &str = "Taskbar.AugmentedEntryPointButton";

/// The rules that make room for VANTA's weather over Windows'.
fn cover_weather_rules(width: u32) -> String {
    format!("{WEATHER_BOX} | Opacity=0\n{WEATHER_BOX} | Width={width}\n")
}

/// The looks for Windows' weather, or the room for VANTA's own over it.
fn weather_part(m: &Mods) -> String {
    match COVER_WEATHER.load(std::sync::atomic::Ordering::Relaxed) {
        0 => weather_rules(m),
        width => cover_weather_rules(width),
    }
}

/// Every rule the chosen add-ons need, one per line.
pub fn rules(m: &Mods) -> String {
    let mut out = theme_rules(m);
    out.push_str(start_rules(m));
    out.push_str(&icon_rules(m));
    let cover = COVER.load(std::sync::atomic::Ordering::Relaxed);
    if cover > 0 {
        // VANTA's own clock: the looks for Windows' clock don't apply.
        out.push_str(&cover_rules(cover));
        out.push_str(&weather_part(m));
        return out;
    }
    out.push_str(&clock_rules(m));
    out.push_str(&weather_part(m));
    out
}

/// Which of the chosen add-ons do nothing on this Windows: one of their
/// rules found no element to change (Explorer's XAML differs between
/// builds, and the weather may not be on the taskbar at all).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Broken {
    pub theme: bool,
    pub start: bool,
    pub icons: bool,
    pub clock: bool,
    pub weather: bool,
}

/// True when a line of `rules` is among the `unmatched` ones.
fn any_unmatched(rules: &str, unmatched: &[String]) -> bool {
    rules
        .lines()
        .any(|l| unmatched.iter().any(|u| u.trim() == l.trim()))
}

fn broken_among(m: &Mods, unmatched: &[String]) -> Broken {
    Broken {
        theme: any_unmatched(&theme_rules(m), unmatched),
        start: any_unmatched(start_rules(m), unmatched),
        icons: any_unmatched(&icon_rules(m), unmatched),
        clock: any_unmatched(&clock_rules(m), unmatched),
        weather: any_unmatched(&weather_rules(m), unmatched),
    }
}

/// What the engine reported as doing nothing, for the add-ons in `m`.
pub fn broken(m: &Mods) -> Broken {
    if !m.any() || crate::shell_guard::allowed().is_err() {
        return Broken::default();
    }
    broken_among(m, &unmatched())
}

/// The rules the engine found no element for (read at most once a second).
fn unmatched() -> Vec<String> {
    use crate::lock_ext::LockSafe;
    static LAST: std::sync::Mutex<Option<(std::time::Instant, Vec<String>)>> =
        std::sync::Mutex::new(None);
    let mut last = LAST.lock_safe();
    if let Some((at, lines)) = last.as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(1) {
            return lines.clone();
        }
    }
    #[cfg(windows)]
    let lines: Vec<String> = {
        use winreg::enums::HKEY_CURRENT_USER;
        winreg::RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(vanta_shell::KEY)
            .and_then(|k| k.get_value::<String, _>("Unmatched"))
            .map(|s| s.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    };
    #[cfg(not(windows))]
    let lines: Vec<String> = Vec::new();
    *last = Some((std::time::Instant::now(), lines.clone()));
    lines
}

fn path() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join("shell-mods.json"))
}

pub fn load() -> Mods {
    path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Mods>(&b).ok())
        .unwrap_or_default()
        .with_parts()
}

fn save(m: &Mods) {
    if let Some(p) = path() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec_pretty(m) {
            let _ = tzt_core::settings::write_whole(p, b);
        }
    }
}

/// Saves the add-ons and has the engine apply them (loading it into
/// Explorer first when needed).
pub fn set(m: &Mods) {
    *TRIED.lock_safe() = None;
    save(m);
    push(m);
}

/// Add-ons being tried on the taskbar without being chosen, and when the
/// page trying them last said it is still there.
static TRIED: std::sync::Mutex<Option<(Mods, std::time::Instant)>> = std::sync::Mutex::new(None);

/// Shows `m` on the taskbar without saving it (`None`: what is chosen
/// again). The page that tries it calls [`preview_alive`] while it does:
/// when it stops (closed, hidden), the chosen add-ons come back by
/// themselves.
pub fn preview(m: Option<&Mods>) {
    static WATCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering;
    match m {
        Some(m) => {
            *TRIED.lock_safe() = Some((m.clone(), std::time::Instant::now()));
            push(m);
            if !WATCHING.swap(true, Ordering::AcqRel) {
                std::thread::spawn(|| loop {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    let mut tried = TRIED.lock_safe();
                    match tried.as_ref() {
                        None => {
                            // Said while the lock is held, so a trying
                            // that starts now starts its own watch.
                            WATCHING.store(false, Ordering::Release);
                            break;
                        }
                        Some((_, seen))
                            if seen.elapsed() > std::time::Duration::from_millis(1200) =>
                        {
                            *tried = None;
                            WATCHING.store(false, Ordering::Release);
                            drop(tried);
                            push(&load());
                            break;
                        }
                        Some(_) => {}
                    }
                });
            }
        }
        None => {
            if TRIED.lock_safe().take().is_some() {
                push(&load());
            }
        }
    }
}

/// The page trying add-ons is still showing.
pub fn preview_alive() {
    if let Some((_, seen)) = TRIED.lock_safe().as_mut() {
        *seen = std::time::Instant::now();
    }
}

/// Counts every reset, so a page showing the add-ons reads them again.
static EPOCH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The add-ons were set from somewhere other than their page: it reads
/// them again.
pub fn touch() {
    EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Changes with every [`reset`] and [`touch`].
pub fn epoch() -> u32 {
    EPOCH.load(std::sync::atomic::Ordering::Relaxed)
}

/// Every add-on off and the taskbar Windows' own again ("Reset
/// everything").
pub fn reset() {
    if load() != Mods::default() {
        set(&Mods::default());
    }
    EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// On VANTA's start: what was chosen before, applied again.
pub fn start() {
    #[cfg(windows)]
    crate::shell_guard::start(vanta_shell::host::explorer_pid());
    let m = load();
    if m.any()
        || !m.start_theme.is_empty()
        || !m.panel_theme.is_empty()
        || !m.settings_theme.is_empty()
    {
        push(&m);
    } else {
        // A look an earlier run left on the Start menu or the panel goes.
        crate::shell_hosts::clear();
    }
}

/// Another try after the safety breaker stopped the add-ons.
pub fn retry() {
    crate::shell_guard::retry();
    push(&load());
}

/// The add-ons on a Windows build they were not tried on, because the user
/// said so: under the safety breaker, which takes that back by itself.
pub fn try_at_own_risk() {
    crate::shell_guard::try_at_own_risk();
    push(&load());
}

/// Off again on a build the add-ons were not tried on.
pub fn stop_trying() {
    crate::shell_guard::stop_trying();
    push(&load());
}

/// Hands the engine what is chosen, or nothing at all while it may not run
/// (a Windows build it wasn't tried on, or the breaker tripped): the choice
/// itself stays saved for when it may.
fn push(m: &Mods) {
    let (rules, files, any, effect) = if crate::shell_guard::allowed().is_ok() {
        (
            rules(m),
            files_rules(&m.files_theme, m.glass),
            m.any()
                || COVER.load(std::sync::atomic::Ordering::Relaxed) > 0
                || COVER_WEATHER.load(std::sync::atomic::Ordering::Relaxed) > 0,
            m.taskbar.effect(),
        )
    } else {
        (String::new(), String::new(), false, "normal")
    };
    #[cfg(windows)]
    vanta_shell::host::set_style(effect);
    #[cfg(not(windows))]
    let _ = effect;
    // The Start menu has an engine of its own, in its own process.
    crate::shell_hosts::set_rules(
        crate::shell_hosts::Host::Start,
        &start_menu_rules(&m.start_theme, m.glass),
    );
    crate::shell_hosts::set_rules(
        crate::shell_hosts::Host::Panel,
        &panel_rules(&m.panel_theme, m.glass),
    );
    crate::shell_hosts::set_rules(
        crate::shell_hosts::Host::Settings,
        &settings_rules(&m.settings_theme, m.glass),
    );
    std::thread::spawn(move || apply(&rules, &files, any));
}

#[cfg(windows)]
fn write_rules(rules: &str, files: &str) {
    use winreg::enums::HKEY_CURRENT_USER;
    if let Ok((k, _)) = winreg::RegKey::predef(HKEY_CURRENT_USER).create_subkey(vanta_shell::KEY) {
        crate::counters::count("registry: value written");
        let _ = k.set_value("Rules", &rules.to_owned());
        // File Explorer's, apart: its windows can be in an Explorer of
        // their own, which reads only these.
        let _ = k.set_value("FileRules", &files.to_owned());
        // What the engine said of the rules before no longer holds.
        let _ = k.delete_value("Unmatched");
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
    /// File Explorer has a look, so its windows are given the engine.
    static FILES_ON: AtomicBool = AtomicBool::new(false);
    static FILES_WATCH: AtomicBool = AtomicBool::new(false);
    /// Wakes the folder-window watch (a look was just chosen).
    static FILES_POKE: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>> =
        std::sync::Mutex::new(None);

    /// Every File Explorer window gets the engine on its own thread (each
    /// has its own XAML), once, as it appears: looked for every two seconds
    /// while File Explorer has a look.
    fn watch_folder_windows() {
        if FILES_WATCH.swap(true, Ordering::AcqRel) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        *FILES_POKE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx.clone());
        // A folder window comes to the front when it opens.
        crate::hub::on_window_change(move || {
            if FILES_ON.load(Ordering::Relaxed) {
                let _ = tx.send(());
            }
        });
        std::thread::spawn(move || {
            let mut seen: Vec<isize> = Vec::new();
            loop {
                if !FILES_ON.load(Ordering::Relaxed) || shell_guard::allowed().is_err() {
                    // A look chosen again later reaches the open windows
                    // through the engine already in them.
                    if rx.recv().is_err() {
                        return;
                    }
                    continue;
                }
                let open = vanta_shell::host::folder_windows();
                seen.retain(|w| open.contains(w));
                for window in open {
                    if seen.contains(&window) {
                        continue;
                    }
                    let Some(dll) = engine_copy() else {
                        break;
                    };
                    crate::counters::count("engine: loaded into a program");
                    match vanta_shell::host::inject_window(&dll, window) {
                        Ok(()) => seen.push(window),
                        Err(e) => log(&format!("a folder window: {e}")),
                    }
                }
                if rx.recv().is_err() {
                    return;
                }
                // The window is in front a moment before it is built.
                std::thread::sleep(Duration::from_millis(300));
                while rx.try_recv().is_ok() {}
            }
        });
    }

    fn load_now() {
        let _one = ONE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(pid) = vanta_shell::host::explorer_pid() else {
            return;
        };
        if LOADED_IN.load(Ordering::Relaxed) == pid {
            crate::counters::count("engine: signal");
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
        crate::counters::count("engine: loaded into a program");
        match vanta_shell::host::inject(&dll) {
            Ok(p) => {
                LOADED_IN.store(p, Ordering::Relaxed);
                shell_guard::loaded(p);
                crate::counters::count("engine: signal");
                vanta_shell::host::refresh();
                wait_on(p);
            }
            Err(e) => log(&e),
        }
    }

    /// The breaker tripped: the add-ons are off (the choice stays saved),
    /// and the user is told once.
    fn trip() {
        ON.store(false, Ordering::Relaxed);
        FILES_ON.store(false, Ordering::Relaxed);
        write_rules("", "");
        crate::counters::count("engine: signal");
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

    /// File Explorer's windows as Windows draws them (the choice stays
    /// saved).
    pub(super) fn files_off() {
        use winreg::enums::HKEY_CURRENT_USER;
        FILES_ON.store(false, Ordering::Relaxed);
        if let Ok((k, _)) =
            winreg::RegKey::predef(HKEY_CURRENT_USER).create_subkey(vanta_shell::KEY)
        {
            crate::counters::count("registry: value written");
            let _ = k.set_value("FileRules", &String::new());
        }
        crate::counters::count("engine: signal");
        vanta_shell::host::refresh();
    }

    pub(super) fn apply(rules: &str, files: &str, any: bool) {
        write_rules(rules, files);
        ON.store(any, Ordering::Relaxed);
        FILES_ON.store(!files.is_empty(), Ordering::Relaxed);
        if !files.is_empty() {
            watch_folder_windows();
            if let Some(tx) = FILES_POKE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
            {
                let _ = tx.send(());
            }
        }
        if any || LOADED_IN.load(Ordering::Relaxed) != 0 {
            load_now();
        }
        // A new Explorer (restarted, or after a crash) gets the engine
        // again, unless it keeps dying with it.
        if any && !WATCH.swap(true, Ordering::AcqRel) {
            watch_explorer();
        }
    }

    /// What the Explorer watch is woken by.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Woke {
        /// The Explorer with the engine ended.
        Gone,
        /// Windows says a taskbar was made: a new Explorer is up.
        Taskbar,
        /// The engine was just loaded.
        Loaded,
    }

    static WOKE: std::sync::Mutex<Option<std::sync::mpsc::Sender<Woke>>> =
        std::sync::Mutex::new(None);

    fn wake(with: Woke) {
        if let Some(tx) = WOKE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            let _ = tx.send(with);
        }
    }

    /// The Explorer the engine was loaded into is waited on: its end wakes
    /// the watch.
    fn wait_on(pid: u32) {
        crate::hub::when_gone(pid, move || {
            if LOADED_IN.load(Ordering::Relaxed) == pid {
                wake(Woke::Gone);
            }
        });
        wake(Woke::Loaded);
    }

    /// The watch: asleep until the Explorer with the engine ends or a new
    /// one has made its taskbar. Nothing is looked up on a timer.
    fn watch_explorer() {
        let (tx, rx) = std::sync::mpsc::channel::<Woke>();
        *WOKE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);
        crate::hub::on_news(|n| {
            if *n == crate::hub::News::Taskbar {
                wake(Woke::Taskbar);
            }
        });
        let loaded = LOADED_IN.load(Ordering::Relaxed);
        if loaded != 0 {
            wait_on(loaded);
        }
        std::thread::spawn(move || {
            // Once, a while after the engine was loaded: Explorer lived
            // through it, which clears the breaker's count.
            let mut confirm = false;
            loop {
                let woke = if confirm {
                    rx.recv_timeout(Duration::from_secs(shell_guard::WINDOW_SECS + 5))
                        .ok()
                } else {
                    rx.recv().ok()
                };
                let now = vanta_shell::host::explorer_pid().unwrap_or(0);
                let loaded = LOADED_IN.load(Ordering::Relaxed);
                match woke {
                    None => {
                        confirm = false;
                        if loaded != 0 && now == loaded {
                            shell_guard::alive();
                        }
                        continue;
                    }
                    Some(Woke::Loaded) => {
                        confirm = true;
                        continue;
                    }
                    Some(Woke::Gone | Woke::Taskbar) => {}
                }
                if loaded != 0 && now != loaded {
                    // The Explorer with the engine is gone.
                    LOADED_IN.store(0, Ordering::Relaxed);
                    confirm = false;
                    if shell_guard::gone() {
                        trip();
                        continue;
                    }
                }
                if !ON.load(Ordering::Relaxed) {
                    continue;
                }
                if woke == Some(Woke::Taskbar)
                    && now != 0
                    && now != LOADED_IN.load(Ordering::Relaxed)
                {
                    // The taskbar's contents are built a moment after it.
                    std::thread::sleep(Duration::from_secs(2));
                    load_now();
                }
            }
        });
    }
}

#[cfg(windows)]
use live::apply;

#[cfg(not(windows))]
fn apply(_rules: &str, _files: &str, _any: bool) {}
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
    // One copy at a time: two threads may ask for it at VANTA's start.
    static COPYING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = COPYING.lock_safe();
    if !dst.exists() {
        std::fs::copy(&src, &dst).ok()?;
        drop_old_copies(&dir, &dst);
    }
    Some(dst)
}

/// Removes the engine's copies of earlier builds from `dir`, keeping
/// `keep`. One that a program still has loaded cannot be removed by
/// Windows and is left for the next time.
pub(crate) fn drop_old_copies(dir: &std::path::Path, keep: &std::path::Path) {
    let Ok(all) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in all.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path != keep && name.starts_with("vanta_shell-") && name.ends_with(".dll") {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_engines_older_copies_are_removed() {
        let dir = std::env::temp_dir().join(format!("vanta-engine-copies-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let keep = dir.join("vanta_shell-10-2.dll");
        for name in [
            "vanta_shell-10-1.dll",
            "vanta_shell-10-2.dll",
            "vanta-start.rules",
            "other.dll",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::create_dir(dir.join("log")).unwrap();
        drop_old_copies(&dir, &keep);
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            left,
            [
                "log",
                "other.dll",
                "vanta-start.rules",
                "vanta_shell-10-2.dll"
            ]
        );
    }

    /// Whatever is chosen together, no two rules set the same property of
    /// the same element: the later one would silently win.
    #[test]
    fn no_two_choices_set_the_same_property() {
        for (theme, _) in TASKBAR_THEMES {
            for hide_start in [false, true] {
                for (clock, _) in CLOCK_STYLES {
                    for (weather, _) in WEATHER_STYLES {
                        let m = Mods {
                            taskbar_theme: (*theme).into(),
                            taskbar: taskbar_look::theme(theme).expect("a theme"),
                            hide_start,
                            clock_style: (*clock).into(),
                            time_color: "#FF60CDFF".into(),
                            date_color: "#FFFFFFFF".into(),
                            weather_style: (*weather).into(),
                            icon_size: "large".into(),
                            spacing: "wide".into(),
                            dock_hover: true,
                            start_theme: String::new(),
                            panel_theme: String::new(),
                            glass: Glass::default(),
                            files_theme: String::new(),
                            settings_theme: String::new(),
                        };
                        let mut seen = std::collections::BTreeSet::new();
                        for line in rules(&m).lines() {
                            let (sel, set) = line.split_once(" | ").expect(line);
                            let prop = set.split('=').next().unwrap_or_default();
                            assert!(
                                seen.insert((sel.to_owned(), prop.to_owned())),
                                "{theme}/{hide_start}/{clock}/{weather}: {sel} | {prop} twice"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_start_theme_has_rules_but_windows() {
        for (id, _) in START_THEMES {
            assert_eq!(
                start_menu_rules(id, Glass::default()).is_empty(),
                id.is_empty(),
                "{id}"
            );
        }
        for (id, _) in FILES_THEMES {
            assert_eq!(
                files_rules(id, Glass::default()).is_empty(),
                id.is_empty(),
                "{id}"
            );
        }
        for (id, _) in PANEL_THEMES {
            assert_eq!(
                panel_rules(id, Glass::default()).is_empty(),
                id.is_empty(),
                "{id}"
            );
        }
        for (id, _) in SETTINGS_THEMES {
            assert_eq!(
                settings_rules(id, Glass::default()).is_empty(),
                id.is_empty(),
                "{id}"
            );
        }
    }

    #[test]
    fn every_theme_has_rules_but_windows() {
        for (id, _) in TASKBAR_THEMES {
            let mut m = Mods::default();
            m.set_theme(id);
            assert_eq!(theme_rules(&m).is_empty(), id.is_empty(), "{id}");
            assert_eq!(m.taskbar_theme, *id);
        }
        let mut m = Mods {
            hide_start: true,
            clock_style: "big".into(),
            time_color: "#FF60CDFF".into(),
            weather_style: "icon".into(),
            ..Mods::default()
        };
        m.set_theme("pills");
        let r = rules(&m);
        assert!(r.contains("LaunchListButton | Width=0"));
        assert!(r.lines().all(|l| l.contains(" | ")));
        assert!(r.contains("TimeInnerTextBlock | Foreground=#FF60CDFF"));
        assert!(r.contains("AugmentedEntryPointButton > TextBlock | Visibility=Collapsed"));
    }

    #[test]
    fn a_file_from_before_the_parts_takes_its_themes_parts() {
        // Only a theme's name was kept: its parts come with it.
        let old: Mods =
            serde_json::from_str(r#"{"taskbar_theme":"pills","hide_start":true}"#).unwrap();
        assert!(!old.taskbar.any());
        let read = old.with_parts();
        assert_eq!(read.taskbar, taskbar_look::theme("pills").unwrap());
        assert!(read.hide_start && read.any());
        // A name that is no longer a theme: Windows' own, not a crash.
        let odd: Mods = serde_json::from_str(r#"{"taskbar_theme":"gone"}"#).unwrap();
        let read = odd.with_parts();
        assert!(read.taskbar_theme.is_empty() && !read.taskbar.any());
        // Parts changed by hand are kept as they are, and named so.
        let mut m = Mods::default();
        m.set_theme("glass");
        m.taskbar.back_strength = 80;
        m.name_theme();
        assert_eq!(m.taskbar_theme, taskbar_look::CUSTOM);
        let text = serde_json::to_string(&m).unwrap();
        assert_eq!(serde_json::from_str::<Mods>(&text).unwrap().with_parts(), m);
        m.taskbar.back_strength = 35;
        m.name_theme();
        assert_eq!(m.taskbar_theme, "glass");
    }

    #[test]
    fn an_add_on_whose_rule_matched_nothing_is_the_broken_one() {
        let mut m = Mods {
            hide_start: true,
            clock_style: "bold".into(),
            weather_style: "soft".into(),
            ..Mods::default()
        };
        m.set_theme("pills");
        assert_eq!(broken_among(&m, &[]), Broken::default());
        let weather = vec!["AugmentedEntryPointButton > TextBlock | Opacity=0.55".to_owned()];
        assert_eq!(
            broken_among(&m, &weather),
            Broken {
                weather: true,
                ..Broken::default()
            }
        );
        let start = vec!["Taskbar.ExperienceToggleButton#LaunchListButton | Width=0".to_owned()];
        assert!(broken_among(&m, &start).start);
        // A line left from rules that are no longer chosen is nobody's.
        let stale = vec!["Taskbar.Gone#Old | Opacity=0".to_owned()];
        assert_eq!(broken_among(&m, &stale), Broken::default());
    }
}
