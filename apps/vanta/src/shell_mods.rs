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
    /// Aesthetics → Advanced → Experimental Explorer styling (`01` §9):
    /// off, nothing of VANTA is loaded into Explorer. Off by default, and
    /// for a file 0.1.0 wrote.
    pub experimental: bool,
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

/// The rules of the taskbar's parts.
fn theme_rules(m: &Mods) -> String {
    m.taskbar.rules()
}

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
    out.push_str(&words_rule(
        "Grid#MainMenu",
        theme != "glass" || !glass.light(),
    ));
    out
}

/// What lies on a look takes Windows' dark theme (light words) on a dark
/// look, the light one on a light glass: with Windows itself in light mode,
/// its dark words would otherwise lie on black.
fn words_rule(selector: &str, dark: bool) -> String {
    let theme = if dark { "Dark" } else { "Light" };
    format!("{selector} | RequestedTheme={theme}\n")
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
    out.push_str(&words_rule(
        "Grid#ControlCenterRegion",
        theme != "glass" || !glass.light(),
    ));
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
    let mut out = format!("Grid#RootPageGrid | Background={under}\n");
    // The accent's wash lies on the window's own material, which follows
    // Windows' mode as its words do.
    if theme != "accent" {
        out.push_str(&words_rule(
            "Grid#RootPageGrid",
            theme != "glass" || !glass.light(),
        ));
    }
    out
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

/// On VANTA's way out: File Explorer's and Settings' looks go with it. Done
/// before this returns.
pub fn leave() {
    LEFT.store(true, std::sync::atomic::Ordering::Relaxed);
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
}

/// Every rule the chosen add-ons need, one per line.
pub fn rules(m: &Mods) -> String {
    let mut out = theme_rules(m);
    out.push_str(start_rules(m));
    out.push_str(&icon_rules(m));
    out.push_str(&clock_rules(m));
    out.push_str(&weather_rules(m));
    out
}

fn path() -> Option<std::path::PathBuf> {
    vanta_core::paths::data_dir().map(|d| d.join("shell-mods.json"))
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
            crate::log::failed("Explorer styling", vanta_core::settings::write_whole(p, b));
        }
    }
}

/// What VANTA hands Explorer now (`01` §9): only Explorer's own looks
/// (the Start menu, quick settings, File Explorer and Settings, and their
/// glass), and only while the experimental styling is on. The taskbar's,
/// its clock's and its weather's add-ons are not handed over: VANTA's own
/// bar, clock and weather took their place.
pub fn explorer_only(m: &Mods) -> Mods {
    if !m.experimental {
        return Mods::default();
    }
    Mods {
        start_theme: m.start_theme.clone(),
        panel_theme: m.panel_theme.clone(),
        files_theme: m.files_theme.clone(),
        settings_theme: m.settings_theme.clone(),
        glass: m.glass,
        experimental: true,
        ..Mods::default()
    }
}

/// Whether Explorer's looks may be offered on this Windows: Windows 11, on
/// a build the engine was tried on (`01` §9: hidden on untested builds;
/// no try at one's own risk here).
pub fn explorer_offered() -> Result<(), crate::shell_guard::Blocked> {
    crate::shell_guard::build_gate(crate::shell_guard::build(), 0)
}

/// Saves Explorer's looks (Aesthetics → Advanced) and hands the engine what
/// they now ask for. Nothing reaches Explorer while the styling was off and
/// still is.
pub fn set_explorer(m: &Mods) {
    let before = explorer_only(&load());
    save(m);
    let now = explorer_only(m);
    if now != before {
        hand(&now);
    }
}

/// On the app's start: Explorer's looks again, when the styling is on.
pub fn start_explorer() {
    let m = explorer_only(&load());
    if !m.experimental || explorer_offered().is_err() {
        return;
    }
    hand(&m);
}

/// Another try at Explorer's looks after the safety breaker stopped them.
pub fn retry_explorer() {
    if !recording() {
        crate::shell_guard::retry();
    }
    hand(&explorer_only(&load()));
}

/// On the app's way out, with the styling on: File Explorer's and
/// Settings' looks go with VANTA (as [`leave`] does).
pub fn leave_explorer() {
    if explorer_only(&load()).experimental && !recording() {
        leave();
    }
}

/// Takes every look off Windows' own programs and loads nothing: the
/// installer's, once a VANTA was ended (0.1.0 hid Windows' clock behind its
/// own) or when it goes. An engine that is still in them gives Windows its
/// own look back, then does nothing until they start again. Whether one
/// was there to hear it.
pub fn take_off() -> bool {
    if let Some(record) = HANDED.lock_safe().as_mut() {
        record.push(Mods::default());
        return false;
    }
    crate::shell_hosts::empty_rules();
    #[cfg(windows)]
    {
        let hive = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        if hive.open_subkey(vanta_shell_engine::KEY).is_err() {
            return false;
        }
        write_rules("", "");
        vanta_shell_engine::host::set_style("normal");
        vanta_shell_engine::host::refresh()
    }
    #[cfg(not(windows))]
    false
}

/// What tests see instead of Explorer: each set of looks handed over, in
/// order. `None`: handed to the engine for real.
static HANDED: std::sync::Mutex<Option<Vec<Mods>>> = std::sync::Mutex::new(None);

/// Tests: the looks are kept for [`handed`] from now on, never handed to
/// Explorer.
#[doc(hidden)]
pub fn record_handed() {
    *HANDED.lock_safe() = Some(Vec::new());
}

/// Tests: the looks handed over since [`record_handed`].
#[doc(hidden)]
pub fn handed() -> Vec<Mods> {
    HANDED.lock_safe().clone().unwrap_or_default()
}

/// The Explorer the engine was loaded into by this run (0: none; the lab
/// VM's trial).
#[doc(hidden)]
pub fn engine_in() -> u32 {
    #[cfg(windows)]
    return live::loaded_in();
    #[cfg(not(windows))]
    0
}

fn recording() -> bool {
    HANDED.lock_safe().is_some()
}

/// Hands `m` to the engine, or to the tests' record.
fn hand(m: &Mods) {
    if let Some(record) = HANDED.lock_safe().as_mut() {
        record.push(m.clone());
        return;
    }
    // Once a run, before anything is loaded: a load an earlier run
    // recorded says nothing about this Explorer.
    static GUARD: std::sync::Once = std::sync::Once::new();
    #[cfg(windows)]
    GUARD.call_once(|| {
        crate::shell_guard::start(vanta_shell_engine::host::explorer_pid());
        // The engine's watchers hear a window come to the front (Start,
        // quick settings, Settings, a folder window open) and a new
        // Explorer's taskbar through the hub: started with the first
        // hand-over.
        crate::hub::start_saved();
    });
    push(m);
}

/// Hands the engine what is chosen, or nothing at all while it may not run
/// (a Windows build it wasn't tried on, or the breaker tripped): the choice
/// itself stays saved for when it may.
///
/// On one thread, the newest choice only: Windows' tool for a folder's
/// rights and the loading take their time, and a slider's last value is the
/// one that stays.
fn push(m: &Mods) {
    use std::sync::mpsc::{channel, Sender};
    static TO: std::sync::OnceLock<std::sync::Mutex<Sender<Mods>>> = std::sync::OnceLock::new();
    let to = TO.get_or_init(|| {
        let (to, from) = channel::<Mods>();
        let begun = std::thread::Builder::new()
            .name("shell-looks".into())
            .spawn(move || {
                while let Ok(first) = from.recv() {
                    put(&from.try_iter().last().unwrap_or(first));
                }
            });
        if let Err(e) = begun {
            crate::log::error("Explorer's looks", &e);
        }
        std::sync::Mutex::new(to)
    });
    LEFT.store(false, std::sync::atomic::Ordering::Relaxed);
    let _ = to.lock_safe().send(m.clone());
}

/// VANTA is on its way out: no look is put on any more.
static LEFT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// [`push`]'s work.
fn put(m: &Mods) {
    if LEFT.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (rules, files, any, effect) = if crate::shell_guard::allowed().is_ok() {
        (
            rules(m),
            files_rules(&m.files_theme, m.glass),
            m.any(),
            m.taskbar.effect(),
        )
    } else {
        (String::new(), String::new(), false, "normal")
    };
    #[cfg(windows)]
    vanta_shell_engine::host::set_style(effect);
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
    apply(&rules, &files, any);
}

#[cfg(windows)]
fn write_rules(rules: &str, files: &str) {
    use winreg::enums::HKEY_CURRENT_USER;
    if let Ok((k, _)) =
        winreg::RegKey::predef(HKEY_CURRENT_USER).create_subkey(vanta_shell_engine::KEY)
    {
        crate::log::failed("Explorer styling", k.set_value("Rules", &rules.to_owned()));
        // File Explorer's, apart: its windows can be in an Explorer of
        // their own, which reads only these.
        crate::log::failed(
            "Explorer styling",
            k.set_value("FileRules", &files.to_owned()),
        );
        // What the engine said of the rules before no longer holds.
        let _ = k.delete_value("Unmatched");
    }
}

#[cfg(windows)]
fn log(line: &str) {
    if let Some(dir) = vanta_core::paths::data_dir() {
        vanta_core::debug::append_debug_log(&dir, &format!("shell add-ons: {line}"));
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
                let open = vanta_shell_engine::host::folder_windows();
                seen.retain(|w| open.contains(w));
                for window in open {
                    if seen.contains(&window) {
                        continue;
                    }
                    let Some(dll) = engine_copy() else {
                        break;
                    };
                    match vanta_shell_engine::host::inject_window(&dll, window) {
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
        let Some(pid) = vanta_shell_engine::host::explorer_pid() else {
            return;
        };
        if LOADED_IN.load(Ordering::Relaxed) == pid {
            vanta_shell_engine::host::refresh();
            return;
        }
        // Never into an Explorer the breaker or the build gate rules out.
        if shell_guard::allowed().is_err() {
            return;
        }
        let Some(dll) = engine_copy() else {
            return;
        };
        match vanta_shell_engine::host::inject(&dll) {
            Ok(p) => {
                LOADED_IN.store(p, Ordering::Relaxed);
                shell_guard::loaded(p);
                vanta_shell_engine::host::refresh();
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
        vanta_shell_engine::host::set_style("normal");
        // Start, quick settings and Settings too: the same engine.
        crate::shell_hosts::let_go();
        log(&format!(
            "stopped: Explorer ended within {} seconds of the engine being loaded, {} times in a row",
            shell_guard::WINDOW_SECS,
            shell_guard::LIMIT
        ));
        crate::home::aesthetics_advanced::stopped();
        crate::home::toasts::say(
            crate::i18n::tr("Explorer styling was stopped to protect Windows"),
            crate::i18n::tr("Open Aesthetics to try again"),
        );
    }

    /// The Explorer the engine is in (0: none).
    pub(super) fn loaded_in() -> u32 {
        LOADED_IN.load(Ordering::Relaxed)
    }

    /// File Explorer's windows as Windows draws them (the choice stays
    /// saved).
    pub(super) fn files_off() {
        use winreg::enums::HKEY_CURRENT_USER;
        FILES_ON.store(false, Ordering::Relaxed);
        if let Ok((k, _)) =
            winreg::RegKey::predef(HKEY_CURRENT_USER).create_subkey(vanta_shell_engine::KEY)
        {
            let _ = k.set_value("FileRules", &String::new());
        }
        vanta_shell_engine::host::refresh();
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
                let now = vanta_shell_engine::host::explorer_pid().unwrap_or(0);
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
/// The engine beside VANTA: `vanta_shell.dll` as installed, or as the
/// build names it (the package `vanta-shell-engine`).
#[cfg(windows)]
pub(crate) fn engine_file() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    ["vanta_shell.dll", "vanta_shell_engine.dll"]
        .into_iter()
        .map(|name| exe.with_file_name(name))
        .find(|f| f.exists())
}
/// The engine as Explorer loads it: a copy of the installed one, named by
/// its size and date (Explorer keeps a loaded copy open for its life, so
/// an update of VANTA writes a new copy instead).
#[cfg(windows)]
fn engine_copy() -> Option<std::path::PathBuf> {
    let src = engine_file()?;
    let meta = std::fs::metadata(&src).ok()?;
    let stamp = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let dir = vanta_core::paths::local_dir()?.join("shell");
    std::fs::create_dir_all(&dir).ok()?;
    let dst = dir.join(format!("vanta_shell-{}-{stamp}.dll", meta.len()));
    // One copy at a time: two threads may ask for it at VANTA's start.
    static COPYING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = COPYING.lock_safe();
    if !dst.exists() {
        copy_whole(&src, &dst).ok()?;
        drop_old_copies(&dir, &dst);
    }
    Some(dst)
}

/// Copies `from` to `to` whole or not at all: a copy cut short (a full disk)
/// would be taken for the engine from then on.
pub(crate) fn copy_whole(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let part = to.with_extension("part");
    let copied = std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, to));
    if copied.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    copied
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

    /// Every choice of the glass is in the rules Explorer is given.
    #[test]
    fn the_glass_s_choices_are_in_its_rules() {
        let glass = Glass::default();
        let others = [
            Glass {
                strength: 80,
                ..glass
            },
            Glass { dim: 90, ..glass },
            Glass {
                tint: [52, 32, 62],
                ..glass
            },
            Glass {
                edge: false,
                ..glass
            },
        ];
        for (what, rules) in [
            ("Start", start_menu_rules as fn(&str, Glass) -> String),
            ("quick settings", panel_rules),
            ("Settings", settings_rules),
            ("File Explorer", files_rules),
        ] {
            let first = rules("glass", glass);
            for other in others {
                // File Explorer's bars and the Settings window have none.
                if matches!(what, "File Explorer" | "Settings") && !other.edge {
                    continue;
                }
                assert_ne!(rules("glass", other), first, "{what}: {other:?}");
            }
        }
        let share = |g: Glass| start_menu_rules("glass", g).contains(&g.brush());
        assert!(share(glass) && others.into_iter().all(share));
    }

    #[test]
    fn a_dark_look_lays_light_words_on_itself() {
        // Windows in light mode drew its dark words on the black and the
        // dark glass (the lab VM, S7).
        let dark = Glass::default();
        let white = Glass {
            tint: [236, 236, 240],
            ..dark
        };
        assert!(!dark.light() && white.light());
        let silver = Glass {
            tint: [120, 120, 128],
            ..dark
        };
        assert!(!silver.light());
        for (rules, root) in [
            (start_menu_rules("midnight", dark), "Grid#MainMenu"),
            (start_menu_rules("clear", dark), "Grid#MainMenu"),
            (start_menu_rules("glass", dark), "Grid#MainMenu"),
            (panel_rules("midnight", dark), "Grid#ControlCenterRegion"),
            (panel_rules("glass", dark), "Grid#ControlCenterRegion"),
            (settings_rules("midnight", dark), "Grid#RootPageGrid"),
            (settings_rules("glass", dark), "Grid#RootPageGrid"),
        ] {
            assert!(
                rules.contains(&format!("{root} | RequestedTheme=Dark\n")),
                "{rules}"
            );
        }
        assert!(start_menu_rules("glass", white).contains("Grid#MainMenu | RequestedTheme=Light\n"));
        assert!(panel_rules("glass", white).contains("RequestedTheme=Light\n"));
        assert!(settings_rules("glass", white).contains("RequestedTheme=Light\n"));
        // The accent's wash leaves the words to Windows' mode.
        assert!(!settings_rules("accent", dark).contains("RequestedTheme"));
        assert!(!files_rules("glass", dark).contains("RequestedTheme"));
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
    fn only_explorers_own_looks_are_handed_over_and_only_while_on() {
        let mut m = Mods {
            start_theme: "glass".into(),
            files_theme: "seamless".into(),
            hide_start: true,
            clock_style: "bold".into(),
            dock_hover: true,
            ..Mods::default()
        };
        m.set_theme("glass");
        assert_eq!(explorer_only(&m), Mods::default(), "off: nothing");
        m.experimental = true;
        let handed = explorer_only(&m);
        assert_eq!(handed.start_theme, "glass");
        assert_eq!(handed.files_theme, "seamless");
        assert!(!handed.any() || handed.files_theme == "seamless");
        assert!(!handed.hide_start && !handed.dock_hover && handed.clock_style.is_empty());
        assert!(!handed.taskbar.any() && handed.taskbar_theme.is_empty());
        assert_eq!(
            rules(&handed),
            rules(&Mods {
                files_theme: "seamless".into(),
                ..Mods::default()
            })
        );
    }
}
