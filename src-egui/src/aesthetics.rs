//! The "Aesthetics" page's Windows side: how the taskbar, the desktop and
//! Windows itself look, read from and written to Windows' own settings —
//! nothing is injected anywhere. Each change is announced to Windows so
//! Explorer picks it up at once; the few that need Explorer restarted say
//! so.

/// Which Windows a choice is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    Any,
    Ten,
    Eleven,
}

impl For {
    pub fn here(self) -> bool {
        match self {
            For::Any => true,
            For::Ten => !crate::tweaks::is_windows_11(),
            For::Eleven => crate::tweaks::is_windows_11(),
        }
    }
}

const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const PERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
const SEARCH: &str = r"Software\Microsoft\Windows\CurrentVersion\Search";
const SHELL_ICONS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Icons";
/// The empty icon Windows itself ships: used in place of the arrow.
/// What earlier versions put in place of the arrow: Windows' own empty
/// icon, which newer Windows 11 draws as a black square.
const OLD_NO_ARROW: &str = r"%windir%\System32\shell32.dll,-50";

/// Where VANTA's see-through icon lives, as the registry names it.
fn no_arrow_path() -> Option<String> {
    let dir = std::path::PathBuf::from(std::env::var_os("ProgramData")?).join("VANTA");
    Some(format!("{},0", dir.join("blank.ico").display()))
}

/// A see-through icon of VANTA's own (every pixel at the faintest alpha:
/// Windows draws a fully empty overlay as a black square), written where
/// every user can read it, put in place of the shortcut arrow.
fn no_arrow() -> Option<String> {
    let dir = std::path::PathBuf::from(std::env::var_os("ProgramData")?).join("VANTA");
    let file = dir.join("blank.ico");
    let bytes: &[u8] = include_bytes!("../../assets/blank.ico");
    if std::fs::read(&file).ok().as_deref() != Some(bytes) {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&file, bytes).ok()?;
    }
    Some(format!("{},0", file.display()))
}

/// Swaps the old empty icon (black squares) for VANTA's see-through one.
/// True when it changed something (the icons are then drawn again).
#[cfg(windows)]
pub fn fix_old_arrow() -> bool {
    let now = sys::machine_sz(SHELL_ICONS, "29");
    if now.is_some() && now == no_arrow_path() {
        // Ours: kept up to date (an earlier one drew black squares).
        let bytes: &[u8] = include_bytes!("../../assets/blank.ico");
        let file = now
            .as_deref()
            .and_then(|v| v.strip_suffix(",0"))
            .map(std::fs::read);
        if !matches!(file, Some(Ok(ref b)) if b.as_slice() == bytes) && no_arrow().is_some() {
            shell::refresh_icons();
            return true;
        }
        return false;
    }
    if now.as_deref() != Some(OLD_NO_ARROW) {
        return false;
    }
    let Some(v) = no_arrow() else { return false };
    if sys::set_machine_sz(SHELL_ICONS, "29", Some(&v)) {
        shell::refresh_icons();
        return true;
    }
    false
}

#[cfg(not(windows))]
pub fn fix_old_arrow() -> bool {
    false
}

/// What is set now, read from Windows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Looks {
    /// 0 left, 1 centre (Windows 11).
    pub align: u32,
    /// 0 always combined, 1 when the taskbar is full, 2 never (labels).
    pub combine: u32,
    /// 0 hidden, 1 icon, 2 box, 3 button (Windows 11).
    pub search: u32,
    pub task_view: bool,
    pub auto_hide: bool,
    pub small_icons: bool,
    pub arrows: bool,
    pub desktop_icons: bool,
    pub dark_apps: bool,
    pub dark_system: bool,
    pub transparency: bool,
    pub accent_titles: bool,
    pub seconds: bool,
}

#[cfg(windows)]
mod sys {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};
    use winreg::RegKey;

    pub fn user_dword(path: &str, name: &str) -> Option<u32> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(path)
            .ok()?
            .get_value(name)
            .ok()
    }

    pub fn set_user_dword(path: &str, name: &str, v: u32) -> bool {
        RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(path)
            .and_then(|(k, _)| k.set_value(name, &v))
            .is_ok()
    }

    pub fn machine_sz(path: &str, name: &str) -> Option<String> {
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(path, KEY_READ)
            .ok()?
            .get_value(name)
            .ok()
    }

    /// Writes (`Some`) or removes (`None`) a machine string value.
    pub fn set_machine_sz(path: &str, name: &str, v: Option<&str>) -> bool {
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        match v {
            Some(v) => hklm
                .create_subkey(path)
                .and_then(|(k, _)| k.set_value(name, &v))
                .is_ok(),
            None => match hklm.open_subkey_with_flags(path, KEY_READ | KEY_WRITE) {
                Ok(k) => k.delete_value(name).is_ok() || k.get_raw_value(name).is_err(),
                Err(_) => true,
            },
        }
    }
}

/// Shows or hides the desktop's icons the way its own menu does.
pub fn toggle_desktop_icons() {
    #[cfg(windows)]
    shell::toggle_desktop_icons();
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod shell {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Shell::{
        SHAppBarMessage, SHChangeNotify, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA,
        SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, FindWindowW, PostMessageW, SendMessageTimeoutW, HWND_BROADCAST,
        SMTO_ABORTIFHUNG, WM_COMMAND, WM_SETTINGCHANGE,
    };

    /// Tells every window a setting changed (`area`: "TraySettings",
    /// "ImmersiveColorSet"…), as Settings does.
    pub fn announce(area: &str) {
        let wide: Vec<u16> = area.encode_utf16().chain(Some(0)).collect();
        // SAFETY: a NUL-terminated string of ours, alive for the call.
        unsafe {
            crate::counters::count("windows: broadcast");
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(wide.as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                500,
                None,
            );
        }
    }

    pub fn auto_hide() -> bool {
        let mut d = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        // SAFETY: a filled APPBARDATA of ours.
        let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) };
        state as u32 & ABS_AUTOHIDE != 0
    }

    pub fn set_auto_hide(on: bool) {
        // SAFETY: plain window lookup; the struct is ours.
        unsafe {
            let mut d = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default(),
                lParam: LPARAM(if on { ABS_AUTOHIDE as isize } else { 0 }),
                ..Default::default()
            };
            SHAppBarMessage(ABM_SETSTATE, &mut d);
        }
    }

    /// Shows or hides the desktop's icons the way its menu does.
    pub fn toggle_desktop_icons() {
        // SAFETY: window lookups and a posted command.
        unsafe {
            let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) else {
                return;
            };
            let view = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null())
                .ok()
                .or_else(|| {
                    // Windows 10: the icons can sit in a WorkerW.
                    let mut after = None;
                    while let Ok(worker) = FindWindowExW(None, after, w!("WorkerW"), PCWSTR::null())
                    {
                        if let Ok(v) = FindWindowExW(
                            Some(worker),
                            None,
                            w!("SHELLDLL_DefView"),
                            PCWSTR::null(),
                        ) {
                            return Some(v);
                        }
                        after = Some(worker);
                    }
                    None
                });
            if let Some(view) = view {
                let _ = PostMessageW(Some(view), WM_COMMAND, WPARAM(0x7402), LPARAM(0));
            }
        }
    }

    /// Icons drawn again (the shortcut arrow changed).
    pub fn refresh_icons() {
        // SAFETY: no pointers are passed.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
}

/// Reads every look from Windows.
pub fn read() -> Looks {
    #[cfg(windows)]
    {
        let d =
            |path: &str, name: &str, default: u32| sys::user_dword(path, name).unwrap_or(default);
        let win11 = crate::tweaks::is_windows_11();
        Looks {
            align: d(ADV, "TaskbarAl", u32::from(win11)),
            combine: d(ADV, "TaskbarGlomLevel", 0),
            search: d(SEARCH, "SearchboxTaskbarMode", 1),
            task_view: d(ADV, "ShowTaskViewButton", 1) != 0,
            auto_hide: shell::auto_hide(),
            small_icons: d(ADV, "TaskbarSmallIcons", 0) != 0,
            arrows: sys::machine_sz(SHELL_ICONS, "29").is_none(),
            desktop_icons: d(ADV, "HideIcons", 0) == 0,
            dark_apps: d(PERS, "AppsUseLightTheme", 1) == 0,
            dark_system: d(PERS, "SystemUsesLightTheme", 1) == 0,
            transparency: d(PERS, "EnableTransparency", 1) != 0,
            accent_titles: d(DWM, "ColorPrevalence", 0) != 0,
            seconds: d(ADV, "ShowSecondsInSystemClock", 0) != 0,
        }
    }
    #[cfg(not(windows))]
    Looks::default()
}

/// Puts `want` in place of `have`, changing only what differs. Returns
/// whether something needs Explorer restarted to show.
pub fn apply(have: &Looks, want: &Looks) -> bool {
    #[cfg(windows)]
    {
        let mut tray = false;
        let mut colors = false;
        let mut restart = false;
        let mut set = |name: &str, v: u32| {
            sys::set_user_dword(ADV, name, v);
            tray = true;
        };
        if have.align != want.align {
            set("TaskbarAl", want.align);
        }
        if have.combine != want.combine {
            set("TaskbarGlomLevel", want.combine);
            set("MMTaskbarGlomLevel", want.combine);
        }
        if have.task_view != want.task_view {
            set("ShowTaskViewButton", u32::from(want.task_view));
        }
        if have.small_icons != want.small_icons {
            set("TaskbarSmallIcons", u32::from(want.small_icons));
        }
        if have.seconds != want.seconds {
            set("ShowSecondsInSystemClock", u32::from(want.seconds));
        }
        if have.search != want.search {
            sys::set_user_dword(SEARCH, "SearchboxTaskbarMode", want.search);
            tray = true;
        }
        if have.auto_hide != want.auto_hide {
            shell::set_auto_hide(want.auto_hide);
        }
        if have.desktop_icons != want.desktop_icons {
            shell::toggle_desktop_icons();
        }
        if have.arrows != want.arrows {
            let blank = if want.arrows { None } else { no_arrow() };
            let ok = want.arrows || blank.is_some();
            if ok && sys::set_machine_sz(SHELL_ICONS, "29", blank.as_deref()) {
                shell::refresh_icons();
                // Icons already drawn keep the arrow until Explorer starts again.
                restart = true;
            }
        }
        for (have, want, name) in [
            (have.dark_apps, want.dark_apps, "AppsUseLightTheme"),
            (have.dark_system, want.dark_system, "SystemUsesLightTheme"),
        ] {
            if have != want {
                sys::set_user_dword(PERS, name, u32::from(!want));
                colors = true;
            }
        }
        if have.transparency != want.transparency {
            sys::set_user_dword(PERS, "EnableTransparency", u32::from(want.transparency));
            colors = true;
        }
        if have.accent_titles != want.accent_titles {
            sys::set_user_dword(DWM, "ColorPrevalence", u32::from(want.accent_titles));
            colors = true;
        }
        if tray {
            shell::announce("TraySettings");
        }
        if colors {
            shell::announce("ImmersiveColorSet");
        }
        restart
    }
    #[cfg(not(windows))]
    {
        let _ = (have, want);
        false
    }
}

#[cfg(test)]
mod owned_values {
    /// What this page sets is set here only: a tweak writing the same value
    /// would show the same choice twice and each would undo the other.
    #[test]
    fn no_tweak_writes_a_value_the_looks_own() {
        let owned = [
            "TaskbarAl",
            "TaskbarGlomLevel",
            "SearchboxTaskbarMode",
            "ShowTaskViewButton",
            "TaskbarSmallIcons",
            "HideIcons",
            "ShowSecondsInSystemClock",
            "AppsUseLightTheme",
            "SystemUsesLightTheme",
            "EnableTransparency",
            "ColorPrevalence",
        ];
        for t in tzt_core::tweaks::catalog::all() {
            for op in &t.ops {
                if let tzt_core::tweaks::Op::Reg { name, .. } = op {
                    assert!(!owned.contains(name), "{} writes {name}", t.id);
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod on_this_pc {
    use super::{apply, read, Looks};

    /// Every look that is the user's own setting, on this PC: changed,
    /// read back from Windows, changed back, read again. The shortcut
    /// arrow is left out (it is the whole PC's and needs Explorer started
    /// again). Run by hand:
    /// `cargo test -p tzt-rig-app --lib looks_go_and_come_back -- --ignored --nocapture`.
    #[test]
    #[ignore = "changes this PC's own settings for a moment"]
    fn looks_go_and_come_back() {
        type Flip = (&'static str, fn(&mut Looks));
        let flips: [Flip; 12] = [
            ("align", |l| l.align = u32::from(l.align == 0)),
            ("combine", |l| {
                l.combine = if l.combine == 0 { 2 } else { 0 }
            }),
            ("search", |l| l.search = if l.search == 0 { 1 } else { 0 }),
            ("task view", |l| l.task_view = !l.task_view),
            ("auto hide", |l| l.auto_hide = !l.auto_hide),
            ("small icons", |l| l.small_icons = !l.small_icons),
            ("desktop icons", |l| l.desktop_icons = !l.desktop_icons),
            ("dark apps", |l| l.dark_apps = !l.dark_apps),
            ("dark system", |l| l.dark_system = !l.dark_system),
            ("transparency", |l| l.transparency = !l.transparency),
            ("accent titles", |l| l.accent_titles = !l.accent_titles),
            ("seconds", |l| l.seconds = !l.seconds),
        ];
        let wait = || std::thread::sleep(std::time::Duration::from_millis(700));
        let start = read();
        let mut bad = Vec::new();
        for (name, flip) in flips {
            let have = read();
            let mut want = have.clone();
            flip(&mut want);
            apply(&have, &want);
            wait();
            let went = read() == want;
            apply(&read(), &have);
            wait();
            let back = read() == have;
            println!("{name}: changed {went}, back {back}");
            if !(went && back) {
                bad.push(name);
            }
        }
        apply(&read(), &start);
        wait();
        assert_eq!(read(), start, "this PC is not as it was");
        assert!(bad.is_empty(), "{bad:?}");
    }
}
