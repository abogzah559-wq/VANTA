//! Windows tweaks: each one a set of registry values, service start types
//! and commands, with what it does in plain words. A tweak is on when all
//! of its values are as it sets them; turning it off puts back what was
//! there before (kept in `tweaks-backup.json`), or Windows' default when
//! nothing was kept.
//!
//! One engine serves the Tweaks list and the Game Optimizer, so a setting
//! has one owner: the optimizer turning SysMain off is the same tweak the
//! list shows as on.
//!
//! What needs administrator rights (machine-wide values, services,
//! power plans) runs in the app started again elevated (`--tweaks`), one
//! prompt for every change made together.

pub mod catalog;

use serde::{Deserialize, Serialize};

/// A registry root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hive {
    /// The signed-in user's.
    User,
    /// The machine's (administrator).
    Machine,
    /// The default user's, used before sign-in (administrator).
    DefaultUser,
}

/// A registry value as a tweak sets it, or its absence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Val {
    Dword(u32),
    Sz(String),
    /// The value is removed (Windows uses its default).
    Missing,
}

/// How a service starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Start {
    Auto,
    DelayedAuto,
    Manual,
    Disabled,
}

impl Start {
    fn code(self) -> u32 {
        match self {
            Self::Auto | Self::DelayedAuto => 2,
            Self::Manual => 3,
            Self::Disabled => 4,
        }
    }
}

/// One change a tweak makes.
#[derive(Debug, Clone)]
pub enum Op {
    Reg {
        hive: Hive,
        path: &'static str,
        name: &'static str,
        on: Val,
        off: Val,
    },
    Service {
        name: &'static str,
        on: Start,
        off: Start,
    },
    /// A command to run when turned on / off (its state is read by the
    /// tweak's `check`).
    Cmd {
        on: &'static [&'static str],
        off: &'static [&'static str],
    },
    /// The power plan `on` (its GUID) made the active one; off, the plan
    /// that was active before, or Windows' Balanced plan.
    Plan { on: &'static str },
    /// An operation an earlier version made that this one no longer makes
    /// (Windows keeps the place itself, refuses it, or never reads it):
    /// kept at its position, so 0.1.0's record is read and its place can
    /// still be put back.
    Dropped(Box<Op>),
}

/// Whether `path` (under `HKCU`) is one of the user's policies, which only
/// an administrator changes.
pub fn user_policy(path: &str) -> bool {
    path.to_ascii_lowercase().starts_with(r"software\policies\")
}

impl Op {
    fn admin(&self) -> bool {
        match self {
            Op::Reg {
                hive: Hive::User,
                path,
                ..
            } => user_policy(path),
            Op::Dropped(op) => op.admin(),
            _ => true,
        }
    }

    /// The operation itself: a dropped one's, as it was made.
    pub fn made(&self) -> &Op {
        match self {
            Op::Dropped(op) => op,
            op => op,
        }
    }
}

/// After a tweak changes, what makes it take effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Restart {
    None,
    Explorer,
    SignOut,
    Reboot,
}

/// A group in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Privacy,
    Gaming,
    Files,
    Taskbar,
    System,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Privacy => "Privacy",
            Self::Gaming => "Games and performance",
            Self::Files => "File Explorer",
            Self::Taskbar => "Taskbar and Start",
            Self::System => "System and updates",
        }
    }

    pub const ALL: [Group; 5] = [
        Group::Gaming,
        Group::Privacy,
        Group::Files,
        Group::Taskbar,
        Group::System,
    ];
}

/// How careful to be with a tweak: the Tweaks page's badge (`07` P2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    /// Only what its sentence says changes.
    Safe,
    /// Turns off a part of Windows someone may use.
    Review,
    /// Changes how Windows schedules, powers, updates or starts.
    Advanced,
}

impl Risk {
    pub fn title(self) -> &'static str {
        match self {
            Self::Safe => "Safe",
            Self::Review => "Review",
            Self::Advanced => "Advanced",
        }
    }
}

/// The filter chip a tweak is under on the Tweaks page (`07` P2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Chip {
    Games,
    Privacy,
    Interface,
    System,
    Network,
}

impl Chip {
    pub const ALL: [Chip; 5] = [
        Chip::Games,
        Chip::Privacy,
        Chip::Interface,
        Chip::System,
        Chip::Network,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Games => "Games",
            Self::Privacy => "Privacy",
            Self::Interface => "Interface",
            Self::System => "System",
            Self::Network => "Network",
        }
    }
}

/// One tweak.
#[derive(Debug, Clone)]
pub struct Tweak {
    pub id: &'static str,
    pub group: Group,
    pub title: &'static str,
    /// What it does and why, in a sentence or two.
    pub what: &'static str,
    pub restart: Restart,
    pub ops: Vec<Op>,
    /// Reads the state of a tweak whose ops are commands, or whose value
    /// means on or off while it is missing too.
    pub check: Option<fn() -> Option<bool>>,
    /// Whether Windows has it on by itself, while its values are missing.
    pub by_itself: fn() -> bool,
    pub risk: Risk,
    /// The capability it needs to show (`None`: every supported Windows).
    pub needs: Option<crate::os::caps::Feature>,
    /// The first build of Windows it does nothing on (`None`: no such).
    pub until: Option<u32>,
    /// No longer offered: it has no effect on the Windows VANTA supports.
    /// It stays so a record of it is still named and undone.
    pub retired: bool,
}

impl Tweak {
    /// Its chip: its group's, or Network.
    pub fn chip(&self) -> Chip {
        if catalog::NETWORK.contains(&self.id) {
            return Chip::Network;
        }
        match self.group {
            Group::Gaming => Chip::Games,
            Group::Privacy => Chip::Privacy,
            Group::Files | Group::Taskbar => Chip::Interface,
            Group::System => Chip::System,
        }
    }

    /// Whether the Tweaks page offers it on `windows`.
    pub fn shows_on(&self, windows: &crate::os::caps::Windows) -> bool {
        !self.retired
            && self.until.is_none_or(|build| windows.build < build)
            && self
                .needs
                .is_none_or(|f| f.on(windows) == crate::os::caps::Availability::Available)
    }

    /// Whether the Tweaks page offers it on this PC.
    pub fn shows(&self) -> bool {
        self.shows_on(crate::os::caps::Windows::this())
    }
}

/// Windows' Balanced power plan.
pub const BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";

/// The Ultimate Performance plan's GUID (Windows' template; 0.1.0 made
/// its copy under the same GUID).
pub const ULTIMATE: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";

/// VANTA's own copy of Ultimate Performance: a GUID only VANTA uses, so
/// the copy is deleted when it is no longer the active plan.
pub const PLAN: &str = "83c637bb-db35-4d63-a975-073e26c3e383";

/// The active power plan's GUID, lowercase.
pub fn active_plan() -> Option<String> {
    let out = sys::output(&["powercfg", "/getactivescheme"])?;
    let start = out.find(": ")? + 2;
    let guid = out.get(start..start + 36)?.to_lowercase();
    is_guid(&guid).then_some(guid)
}

/// Whether `s` is a GUID as `powercfg` writes it.
pub fn is_guid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// Whether a power plan `guid` is on this PC.
fn plan_exists(guid: &str) -> bool {
    sys::output(&["powercfg", "/list"]).is_some_and(|o| o.to_lowercase().contains(guid))
}

/// Makes power plan `guid` the active one. VANTA's copy of Ultimate
/// Performance is made first when it is the one, and deleted once another
/// is active.
pub fn set_plan(guid: &str) -> Result<(), String> {
    if !is_guid(guid) {
        return Err(format!("{guid}: not a power plan"));
    }
    if guid == PLAN && !plan_exists(PLAN) {
        sys::run(&["powercfg", "-duplicatescheme", ULTIMATE, PLAN])?;
    }
    sys::run(&["powercfg", "-setactive", guid])?;
    if guid != PLAN && plan_exists(PLAN) {
        sys::run(&["powercfg", "-delete", PLAN])?;
    }
    Ok(())
}

/// The tweak's state: on, off, or `None` when it can't be read.
pub fn is_on(t: &Tweak) -> Option<bool> {
    if let Some(check) = t.check {
        return check();
    }
    let mut any = false;
    for op in &t.ops {
        match op {
            Op::Reg {
                hive,
                path,
                name,
                on,
                ..
            } => {
                any = true;
                if sys::read(*hive, path, name) != *on {
                    return Some(false);
                }
            }
            Op::Service { name, on, .. } => {
                any = true;
                if sys::service_start(name)? != on.code() {
                    return Some(false);
                }
            }
            Op::Plan { on } => {
                any = true;
                let active = active_plan()?;
                if active != *on && active != ULTIMATE {
                    return Some(false);
                }
            }
            Op::Cmd { .. } | Op::Dropped(_) => {}
        }
    }
    any.then_some(true)
}

/// The two parts of a tweak: what the user's own settings hold (`HKCU`),
/// made by the app itself, and what needs administrator rights (the
/// machine's settings, the default user's, the user's own policies,
/// services, the catalog's commands and the power plan), made by the
/// elevated task (`01` §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    User,
    Machine,
}

impl Part {
    pub fn of(op: &Op) -> Part {
        if op.admin() {
            Part::Machine
        } else {
            Part::User
        }
    }
}

/// Whether `before` can be what 0.1.0 recorded for `t` (`apply`): one
/// entry per operation 0.1.0 had (a tweak only gains operations at its
/// end since), a value for a registry value, a start type (0 to 4) for a
/// service, nothing for a command or the power plan (0.1.0's was one).
pub fn fits(t: &Tweak, before: &[Option<Val>]) -> bool {
    !before.is_empty()
        && before.len() <= t.ops.len()
        && t.ops.iter().zip(before).all(|(op, b)| {
            matches!(
                (op.made(), b),
                (Op::Reg { .. }, _)
                    | (Op::Service { .. }, None | Some(Val::Dword(0..=4)))
                    | (Op::Cmd { .. }, None)
                    | (Op::Plan { .. }, None | Some(Val::Sz(_)))
            )
        })
}

/// When VANTA last started Explorer over (seconds since 1970; 0: never).
static EXPLORER_RESTARTED_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// When [`restart_explorer`] last ran, so an Explorer that goes away right
/// after is known to be VANTA's own doing and not a crash.
pub fn explorer_restarted_at() -> u64 {
    EXPLORER_RESTARTED_AT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Restarts Explorer (for taskbar and Explorer tweaks).
pub fn restart_explorer() {
    mark_explorer_restarted();
    let _ = sys::run(&["taskkill", "/F", "/IM", "explorer.exe"]);
    wait_for_explorer();
}

/// Restarts Explorer with its icon cache deleted while it is down, so the
/// icons and their overlays are drawn afresh: after a plain restart the
/// shortcut arrow put back stays as the cache holds it.
pub fn restart_explorer_afresh() {
    mark_explorer_restarted();
    let _ = sys::run(&["taskkill", "/F", "/IM", "explorer.exe"]);
    std::thread::sleep(std::time::Duration::from_millis(600));
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        delete_icon_caches(std::path::Path::new(&local));
    }
    wait_for_explorer();
}

fn mark_explorer_restarted() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    EXPLORER_RESTARTED_AT.store(now, std::sync::atomic::Ordering::Relaxed);
}

/// Deletes Explorer's icon caches under `local` (`%LOCALAPPDATA%`):
/// `IconCache.db` and `Microsoft\Windows\Explorer\iconcache*`.
fn delete_icon_caches(local: &std::path::Path) {
    let _ = std::fs::remove_file(local.join("IconCache.db"));
    if let Ok(entries) = std::fs::read_dir(local.join(r"Microsoft\Windows\Explorer")) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with("iconcache") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// The full path of one of Windows' own programs ("explorer.exe",
/// "powershell", "schtasks"…), so a program with the same name somewhere
/// else on the PATH can never run in its place — this matters most when
/// VANTA runs as administrator. A name with a folder in it is kept.
pub fn system_tool(name: &str) -> std::path::PathBuf {
    if name.contains(['\\', '/']) {
        return std::path::PathBuf::from(name);
    }
    let windir = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    let file = if std::path::Path::new(name).extension().is_some() {
        name.to_owned()
    } else {
        format!("{name}.exe")
    };
    match file.to_lowercase().as_str() {
        "explorer.exe" => windir.join(file),
        "powershell.exe" => windir.join(r"System32\WindowsPowerShell\v1.0").join(file),
        _ => windir.join("System32").join(file),
    }
}

/// Windows starts its shell again by itself once Explorer is ended. Only
/// if it hasn't after a few seconds is it started here — as a normal user,
/// never with this program's administrator rights.
pub(crate) fn wait_for_explorer() {
    for _ in 0..16 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if sys::output(&["tasklist", "/FI", "IMAGENAME eq explorer.exe", "/NH"])
            .is_some_and(|o| o.to_lowercase().contains("explorer.exe"))
        {
            return;
        }
    }
    let explorer = system_tool("explorer.exe");
    let _ = sys::run(&["runas", "/trustlevel:0x20000", &explorer.to_string_lossy()]);
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) mod sys {
    use super::{Hive, Val};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn root(h: Hive) -> (HKEY, String) {
        match h {
            Hive::User => (HKEY_CURRENT_USER, String::new()),
            Hive::Machine => (HKEY_LOCAL_MACHINE, String::new()),
            Hive::DefaultUser => (HKEY_USERS, ".DEFAULT\\".to_owned()),
        }
    }

    pub fn read(h: Hive, path: &str, name: &str) -> Val {
        let (key, prefix) = root(h);
        let p = wide(&format!("{prefix}{path}"));
        let n = wide(name);
        let mut kind = REG_VALUE_TYPE(0);
        let mut buf = [0u8; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: NUL-terminated strings; the buffer and its length match.
        let r = unsafe {
            RegGetValueW(
                key,
                PCWSTR(p.as_ptr()),
                PCWSTR(n.as_ptr()),
                RRF_RT_REG_DWORD | RRF_RT_REG_SZ,
                Some(&mut kind),
                Some(buf.as_mut_ptr().cast()),
                Some(&mut len),
            )
        };
        if r != ERROR_SUCCESS {
            return Val::Missing;
        }
        if kind == REG_DWORD {
            Val::Dword(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]))
        } else {
            let units: Vec<u16> = buf[..len as usize]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .take_while(|&u| u != 0)
                .collect();
            Val::Sz(String::from_utf16_lossy(&units))
        }
    }

    /// Whether this PC can hibernate at all (its firmware's S4), whether
    /// hibernation is on or off.
    pub fn can_hibernate() -> bool {
        use windows::Win32::System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES};
        let mut caps = SYSTEM_POWER_CAPABILITIES::default();
        // SAFETY: a struct of Windows' own, filled by it.
        unsafe { GetPwrCapabilities(&mut caps) && caps.SystemS4 }
    }

    /// A service's start type code (2 automatic, 3 manual, 4 disabled).
    pub fn service_start(name: &str) -> Option<u32> {
        match read(
            Hive::Machine,
            &format!("SYSTEM\\CurrentControlSet\\Services\\{name}"),
            "Start",
        ) {
            Val::Dword(d) => Some(d),
            _ => None,
        }
    }

    /// Runs a program without a window and waits for it.
    pub fn run(cmd: &[&str]) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        let Some((prog, args)) = cmd.split_first() else {
            return Ok(());
        };
        let status = std::process::Command::new(super::system_tool(prog))
            .args(args)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|e| format!("{prog}: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{prog} {}", status.code().unwrap_or(-1)))
        }
    }

    /// Runs a program and returns what it printed.
    pub fn output(cmd: &[&str]) -> Option<String> {
        use std::os::windows::process::CommandExt;
        let (prog, args) = cmd.split_first()?;
        let out = std::process::Command::new(super::system_tool(prog))
            .args(args)
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    }
}

#[cfg(not(windows))]
pub(crate) mod sys {
    use super::{Hive, Val};
    pub fn read(_: Hive, _: &str, _: &str) -> Val {
        Val::Missing
    }
    pub fn can_hibernate() -> bool {
        false
    }
    pub fn service_start(_: &str) -> Option<u32> {
        None
    }
    pub fn run(_: &[&str]) -> Result<(), String> {
        Err("Windows only".into())
    }
    pub fn output(_: &[&str]) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explorers_icon_caches_are_deleted() {
        let local = tempfile::tempdir().unwrap();
        let explorer = local.path().join(r"Microsoft\Windows\Explorer");
        std::fs::create_dir_all(&explorer).unwrap();
        let keep = ["thumbcache_32.db", "ExplorerStartupLog.etl"];
        for name in ["iconcache_32.db", "IconCache_idx.db"].iter().chain(&keep) {
            std::fs::write(explorer.join(name), b"x").unwrap();
        }
        std::fs::write(local.path().join("IconCache.db"), b"x").unwrap();
        std::fs::write(local.path().join("other.db"), b"x").unwrap();
        delete_icon_caches(local.path());
        let mut left: Vec<String> = std::fs::read_dir(&explorer)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["ExplorerStartupLog.etl", "thumbcache_32.db"]);
        assert!(!local.path().join("IconCache.db").exists());
        assert!(local.path().join("other.db").exists());
    }

    #[test]
    fn values_fit_a_tweak_only_as_read() {
        let sysmain = catalog::find("sysmain_off").unwrap();
        assert!(fits(&sysmain, &[Some(Val::Dword(2))]));
        assert!(fits(&sysmain, &[None]));
        assert!(!fits(&sysmain, &[Some(Val::Dword(5))]));
        assert!(!fits(&sysmain, &[Some(Val::Sz("2".into()))]));
        assert!(!fits(&sysmain, &[]));
        let paths = catalog::find("long_paths_on").unwrap();
        assert!(fits(&paths, &[Some(Val::Missing)]));
        assert!(fits(&paths, &[None]));
        assert!(!fits(&paths, &[None, None]));
        // 0.1.0's record of a tweak that gained an operation since.
        let background = catalog::find("background_apps_off").unwrap();
        assert_eq!(background.ops.len(), 2);
        assert!(fits(&background, &[Some(Val::Dword(0))]));
        // 0.1.0's power plan was a command: nothing recorded.
        let ultimate = catalog::find("power_ultimate").unwrap();
        assert!(fits(&ultimate, &[None]));
        assert!(fits(&ultimate, &[Some(Val::Sz(BALANCED.into()))]));
        assert!(!fits(&ultimate, &[Some(Val::Dword(1))]));
        let hibernate = catalog::find("hibernate_off").unwrap();
        assert!(fits(&hibernate, &vec![None; hibernate.ops.len()]));
        assert!(!fits(
            &hibernate,
            &vec![Some(Val::Dword(1)); hibernate.ops.len()]
        ));
    }

    #[test]
    fn windows_tools_are_found_by_full_path() {
        let t = super::system_tool("schtasks")
            .to_string_lossy()
            .to_lowercase();
        assert!(t.ends_with(r"system32\schtasks.exe"), "{t}");
        let e = super::system_tool("explorer.exe")
            .to_string_lossy()
            .to_lowercase();
        assert!(
            e.ends_with(r"windows\explorer.exe") && !e.contains("system32"),
            "{e}"
        );
        let p = super::system_tool("powershell")
            .to_string_lossy()
            .to_lowercase();
        assert!(p.ends_with(r"v1.0\powershell.exe"), "{p}");
    }

    #[test]
    fn every_tweak_has_ops_words_and_a_unique_id() {
        let all = catalog::all();
        assert!(all.len() >= 60, "{}", all.len());
        let mut ids = std::collections::BTreeSet::new();
        for t in &all {
            assert!(ids.insert(t.id), "duplicate {}", t.id);
            assert!(!t.ops.is_empty(), "{}", t.id);
            assert!(!t.title.is_empty() && t.what.len() > 20, "{}", t.id);
            if t.ops.iter().all(|o| matches!(o, Op::Cmd { .. })) {
                assert!(t.check.is_some(), "{} needs a check", t.id);
            }
        }
    }

    #[test]
    fn power_plans_are_known_by_their_guid() {
        for g in [BALANCED, ULTIMATE, PLAN] {
            assert!(is_guid(g), "{g}");
        }
        assert!(!is_guid("381b4222-f694-41f0-9685-ff5bb260df2"));
        assert!(!is_guid("381b4222xf694-41f0-9685-ff5bb260df2e"));
        assert!(!is_guid("SCHEME_BALANCED"));
        assert!(set_plan("SCHEME_BALANCED").is_err());
    }

    /// Two tweaks that write the same value or service would fight: turning
    /// one off would silently undo the other.
    #[test]
    fn no_two_tweaks_change_the_same_thing() {
        let mut owner: std::collections::BTreeMap<String, &str> = Default::default();
        let mut clashes = Vec::new();
        for t in &catalog::all() {
            for op in &t.ops {
                let key = match op.made() {
                    Op::Reg {
                        hive, path, name, ..
                    } => format!("{hive:?}\\{}\\{name}", path.to_lowercase()),
                    Op::Service { name, .. } => format!("service {name}"),
                    Op::Plan { .. } => "power plan".to_owned(),
                    Op::Cmd { .. } | Op::Dropped(_) => continue,
                };
                if let Some(first) = owner.insert(key.clone(), t.id) {
                    if first != t.id {
                        clashes.push(format!("{first} / {}: {key}", t.id));
                    }
                }
            }
        }
        assert!(clashes.is_empty(), "{}", clashes.join("\n"));
    }

    fn has(t: &Tweak, part: Part) -> bool {
        t.ops.iter().any(|op| Part::of(op) == part)
    }

    /// A user's policy (`HKCU\Software\Policies`) is the administrator's
    /// to change: the app's own write is refused.
    #[test]
    fn the_users_policies_need_rights() {
        assert!(user_policy(
            r"Software\Policies\Microsoft\Windows\WindowsAI"
        ));
        assert!(user_policy(r"SOFTWARE\POLICIES\Microsoft"));
        assert!(!user_policy(
            r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer"
        ));
        let t = catalog::find("click_to_do_off").unwrap();
        assert!(!has(&t, Part::User));
    }

    #[test]
    fn a_tweak_splits_into_the_users_part_and_the_machines() {
        // The user's own settings only.
        let fse = catalog::find("fse_off").unwrap();
        assert!(has(&fse, Part::User) && !has(&fse, Part::Machine));
        // The machine's settings only.
        let paths = catalog::find("long_paths_on").unwrap();
        assert!(!has(&paths, Part::User) && has(&paths, Part::Machine));
        // A service and a command need rights too.
        assert!(has(&catalog::find("sysmain_off").unwrap(), Part::Machine));
        assert!(has(&catalog::find("hibernate_off").unwrap(), Part::Machine));
    }
}
