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
pub mod optimizer;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
}

impl Op {
    fn admin(&self) -> bool {
        !matches!(
            self,
            Op::Reg {
                hive: Hive::User,
                ..
            }
        )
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
    /// Reads the state of a tweak whose ops are commands.
    pub check: Option<fn() -> Option<bool>>,
}

impl Tweak {
    pub fn admin(&self) -> bool {
        self.ops.iter().any(Op::admin)
    }
}

/// What was there before each tweak was turned on, per tweak and op.
type Backup = BTreeMap<String, Vec<Option<Val>>>;

fn backup_path(dir: &Path) -> PathBuf {
    dir.join("tweaks-backup.json")
}

fn load_backup(dir: &Path) -> Backup {
    std::fs::read_to_string(backup_path(dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_backup(dir: &Path, b: &Backup) {
    if let Ok(s) = serde_json::to_string_pretty(b) {
        let _ = crate::settings::write_whole(backup_path(dir), s);
    }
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
            Op::Cmd { .. } => {}
        }
    }
    any.then_some(true)
}

/// The tweaks VANTA turned on that are still on: those it kept a "before"
/// for. A setting that was already that way before VANTA is not one.
pub fn turned_on_here(dir: &Path) -> Vec<Tweak> {
    let backup = load_backup(dir);
    catalog::all()
        .into_iter()
        .filter(|t| backup.contains_key(t.id) && is_on(t) != Some(false))
        .collect()
}

/// Turns tweaks on or off: `(id, on)` pairs. Returns what failed.
pub fn apply(dir: &Path, changes: &[(String, bool)]) -> Vec<String> {
    let mut backup = load_backup(dir);
    let mut failed = Vec::new();
    for (id, on) in changes {
        let Some(t) = catalog::find(id) else {
            failed.push(format!("{id}: unknown"));
            continue;
        };
        if *on {
            // What is there now, to put back later (kept from the first time).
            if !backup.contains_key(id) {
                let before = t
                    .ops
                    .iter()
                    .map(|op| match op {
                        Op::Reg {
                            hive, path, name, ..
                        } => Some(sys::read(*hive, path, name)),
                        Op::Service { name, .. } => sys::service_start(name).map(Val::Dword),
                        Op::Cmd { .. } => None,
                    })
                    .collect();
                backup.insert((*id).to_owned(), before);
            }
        }
        let saved = if *on { None } else { backup.remove(id) };
        for (i, op) in t.ops.iter().enumerate() {
            let before = saved.as_ref().and_then(|b| b.get(i).cloned().flatten());
            let r = match op {
                Op::Reg {
                    hive,
                    path,
                    name,
                    on: v_on,
                    off,
                } => {
                    let v = if *on {
                        v_on.clone()
                    } else {
                        before.unwrap_or_else(|| off.clone())
                    };
                    sys::write(*hive, path, name, &v)
                }
                Op::Service {
                    name,
                    on: s_on,
                    off,
                } => {
                    if *on {
                        sys::set_service(name, *s_on)
                    } else {
                        match before {
                            Some(Val::Dword(code)) => sys::set_service_code(name, code),
                            _ => sys::set_service(name, *off),
                        }
                    }
                }
                Op::Cmd { on: c_on, off } => sys::run(if *on { c_on } else { off }),
            };
            if let Err(e) = r {
                failed.push(format!("{}: {e}", t.id));
            }
        }
    }
    save_backup(dir, &backup);
    failed
}

/// A request for the elevated helper, and its answer.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Request {
    pub changes: Vec<(String, bool)>,
    /// A Game Optimizer step to run instead (1, 2 or 3).
    #[serde(default)]
    pub optimizer_step: Option<u8>,
}

/// Runs a request (in the elevated helper): writes progress and the
/// result next to the request file.
pub fn run_request(dir: &Path, request_file: &Path) -> i32 {
    let Ok(text) = std::fs::read_to_string(request_file) else {
        return 2;
    };
    let Ok(req) = serde_json::from_str::<Request>(&text) else {
        return 2;
    };
    let result_file = request_file.with_extension("result.json");
    let progress_file = request_file.with_extension("progress.txt");
    let failed = if let Some(step) = req.optimizer_step {
        optimizer::run_step(dir, step, &progress_file)
    } else {
        apply(dir, &req.changes)
    };
    let _ = crate::settings::write_whole(
        &result_file,
        serde_json::to_string(&failed).unwrap_or_default(),
    );
    i32::from(!failed.is_empty())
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
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    EXPLORER_RESTARTED_AT.store(now, std::sync::atomic::Ordering::Relaxed);
    let _ = sys::run(&["taskkill", "/F", "/IM", "explorer.exe"]);
    wait_for_explorer();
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
    use super::{Hive, Start, Val};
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

    pub fn write(h: Hive, path: &str, name: &str, v: &Val) -> Result<(), String> {
        let (key, prefix) = root(h);
        let p = wide(&format!("{prefix}{path}"));
        let n = wide(name);
        let mut sub = HKEY::default();
        // SAFETY: NUL-terminated strings; the key is closed below.
        unsafe {
            if let Val::Missing = v {
                let r = RegOpenKeyExW(key, PCWSTR(p.as_ptr()), Some(0), KEY_SET_VALUE, &mut sub);
                if r != ERROR_SUCCESS {
                    return Ok(()); // no key: nothing to remove
                }
                let _ = RegDeleteValueW(sub, PCWSTR(n.as_ptr()));
                let _ = RegCloseKey(sub);
                return Ok(());
            }
            let r = RegCreateKeyExW(
                key,
                PCWSTR(p.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut sub,
                None,
            );
            if r != ERROR_SUCCESS {
                return Err(format!("{path}: access denied ({})", r.0));
            }
            let r = match v {
                Val::Dword(d) => RegSetValueExW(
                    sub,
                    PCWSTR(n.as_ptr()),
                    None,
                    REG_DWORD,
                    Some(&d.to_le_bytes()),
                ),
                Val::Sz(s) => {
                    let w = wide(s);
                    let bytes: Vec<u8> = w.iter().flat_map(|u| u.to_le_bytes()).collect();
                    RegSetValueExW(sub, PCWSTR(n.as_ptr()), None, REG_SZ, Some(&bytes))
                }
                Val::Missing => ERROR_SUCCESS,
            };
            let _ = RegCloseKey(sub);
            if r != ERROR_SUCCESS {
                return Err(format!("{path}\\{name}: {}", r.0));
            }
        }
        Ok(())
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

    pub fn set_service_code(name: &str, code: u32) -> Result<(), String> {
        let start = match code {
            2 => "auto",
            3 => "demand",
            4 => "disabled",
            _ => return Ok(()),
        };
        run(&["sc.exe", "config", name, "start=", start])?;
        if code == 4 {
            let _ = run(&["sc.exe", "stop", name]);
        }
        Ok(())
    }

    pub fn set_service(name: &str, s: Start) -> Result<(), String> {
        if s == Start::DelayedAuto {
            run(&["sc.exe", "config", name, "start=", "delayed-auto"])?;
            let _ = run(&["sc.exe", "start", name]);
            return Ok(());
        }
        set_service_code(name, s.code())?;
        if s == Start::Auto {
            let _ = run(&["sc.exe", "start", name]);
        }
        Ok(())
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
    use super::{Hive, Start, Val};
    pub fn read(_: Hive, _: &str, _: &str) -> Val {
        Val::Missing
    }
    pub fn write(_: Hive, _: &str, _: &str, _: &Val) -> Result<(), String> {
        Err("Windows only".into())
    }
    pub fn service_start(_: &str) -> Option<u32> {
        None
    }
    pub fn set_service_code(_: &str, _: u32) -> Result<(), String> {
        Err("Windows only".into())
    }
    pub fn set_service(_: &str, _: Start) -> Result<(), String> {
        Err("Windows only".into())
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

    use super::*;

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

    /// Two tweaks that write the same value or service would fight: turning
    /// one off would silently undo the other.
    #[test]
    fn no_two_tweaks_change_the_same_thing() {
        let mut owner: std::collections::BTreeMap<String, &str> = Default::default();
        let mut clashes = Vec::new();
        for t in &catalog::all() {
            for op in &t.ops {
                let key = match op {
                    Op::Reg {
                        hive, path, name, ..
                    } => format!("{hive:?}\\{}\\{name}", path.to_lowercase()),
                    Op::Service { name, .. } => format!("service {name}"),
                    Op::Cmd { .. } => continue,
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

    /// Every tweak that only changes the signed-in user's own values, on
    /// this PC: turned on, read back from Windows, turned off, and every
    /// value compared with what was there before. One that is already on
    /// is left alone. Run by hand:
    /// `cargo test -p tzt-core --lib on_this_pc -- --ignored --nocapture`.
    #[cfg(windows)]
    #[test]
    #[ignore = "changes this PC's own settings for a moment"]
    fn user_tweaks_go_on_and_come_back_on_this_pc() {
        let dir = tempfile::tempdir().unwrap();
        let eleven = match sys::read(
            Hive::Machine,
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "CurrentBuildNumber",
        ) {
            Val::Sz(build) => build.trim().parse::<u32>().is_ok_and(|b| b >= 22000),
            _ => false,
        };
        // The page leaves out what is for the other Windows.
        let other = if eleven {
            "(Windows 10)"
        } else {
            "(Windows 11)"
        };
        let mut bad = Vec::new();
        let mut done = 0;
        for t in catalog::all() {
            if t.title.contains(other) {
                println!("not here   {}", t.id);
                continue;
            }
            let values: Vec<(Hive, &str, &str, Val)> = t
                .ops
                .iter()
                .filter_map(|op| match op {
                    Op::Reg {
                        hive: Hive::User,
                        path,
                        name,
                        on,
                        ..
                    } => Some((Hive::User, *path, *name, on.clone())),
                    _ => None,
                })
                .collect();
            if t.check.is_some() || values.len() != t.ops.len() {
                // The whole PC's settings, services and commands are only read
                // here; they are changed on a test machine.
                let reads = match is_on(&t) {
                    Some(true) => "reads on",
                    Some(false) => "reads off",
                    None => "cannot be read",
                };
                println!("elsewhere  {} ({reads})", t.id);
                continue;
            }
            // One that is on here already is tried the other way round:
            // off, then on again.
            let Some(was_on) = is_on(&t) else {
                bad.push(format!("{}: cannot be read", t.id));
                continue;
            };
            let before: Vec<Val> = values
                .iter()
                .map(|(h, p, n, _)| sys::read(*h, p, n))
                .collect();
            let mut failed = apply(dir.path(), &[(t.id.to_owned(), !was_on)]);
            let changed = is_on(&t) == Some(!was_on);
            failed.extend(apply(dir.path(), &[(t.id.to_owned(), was_on)]));
            let mut back = true;
            for ((h, p, n, _), was) in values.iter().zip(&before) {
                if sys::read(*h, p, n) != *was {
                    back = false;
                    let _ = sys::write(*h, p, n, was);
                }
            }
            if changed && back && failed.is_empty() {
                done += 1;
                println!(
                    "ok         {} ({})",
                    t.id,
                    if was_on {
                        "off and on again"
                    } else {
                        "on and off again"
                    }
                );
            } else {
                bad.push(format!(
                    "{}: changed {changed}, back {back}, {}",
                    t.id,
                    failed.join("; ")
                ));
            }
        }
        println!("{done} changed and came back");
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn user_only_tweaks_need_no_admin() {
        let t = catalog::find("show_file_extensions").unwrap();
        assert!(!t.admin());
        assert!(catalog::find("telemetry_off").unwrap().admin());
    }
}
