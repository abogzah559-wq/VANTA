//! What VANTA's installer does, apart from its window (`bin/setup.rs`):
//! the files it carries, the choices, and each step of putting VANTA on a
//! PC or taking it off again.
//!
//! The files travel as a zip added to the end of the installer itself; a
//! development build reads one named by `VANTA_SETUP_FROM` instead. The
//! same program is the uninstaller: it is copied into the install folder
//! as `uninstall.exe`.

use crate::desktop_icons::{known_folder, wide};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Every file VANTA is made of, as named in the payload and on the drive.
pub const FILES: &[&str] = &[
    "vanta.exe",
    "vanta-video.exe",
    "vanta-capture.exe",
    "vanta-fps.exe",
    "vanta-dock.exe",
    "vanta_shell.dll",
    "CHANGELOG.md",
    "THIRD-PARTY-NOTICES.txt",
];

/// Files of earlier versions, removed when found.
const GONE: &[&str] = &[
    "vanta-files.exe",
    "vanta-service.exe",
    "vanta-wallpaper.exe",
    "MonoPosixHelper.dll",
    "libMonoPosixHelper.dll",
];

/// The CPU driver's own setup, in the payload.
pub const DRIVER: &str = "PawnIO_setup.exe";
/// The version the payload carries, one line.
pub const VERSION_FILE: &str = "version.txt";
/// The uninstaller's name in the install folder.
pub const UNINSTALLER: &str = "uninstall.exe";

const PROGRAMS: &[&str] = &[
    "vanta.exe",
    "vanta-wallpaper.exe",
    "vanta-video.exe",
    "vanta-capture.exe",
    "vanta-dock.exe",
    "vanta-files.exe",
];
const KEY: &str = "Software\\VANTA";
const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\VANTA";
const NO_WINDOW: u32 = 0x0800_0000;

/// What the person chose (or, for an update, what was chosen before).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub dir: PathBuf,
    pub desktop_shortcut: bool,
    /// The PawnIO driver, for the processor's temperature and power.
    pub cpu_driver: bool,
    /// Let the recorder save into folders Windows Security protects.
    pub allow_saving: bool,
    /// An update started by VANTA itself: no questions, and VANTA is
    /// started again saying it was updated.
    pub update: bool,
}

impl Options {
    /// The choices to start from: where VANTA already is and what was
    /// chosen then, or the defaults of a first install.
    pub fn found() -> Self {
        let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey(KEY)
            .ok();
        let dir = key
            .as_ref()
            .and_then(|k| k.get_value::<String, _>("InstallDir").ok())
            .map(PathBuf::from)
            .filter(|p| safe_dir(p))
            .unwrap_or_else(default_dir);
        let declined = key
            .as_ref()
            .and_then(|k| k.get_value::<u32, _>("NoCpuDriver").ok())
            == Some(1);
        let first = key.is_none();
        Self {
            dir,
            desktop_shortcut: first || desktop_link().is_some_and(|p| p.exists()),
            cpu_driver: !declined,
            allow_saving: false,
            update: false,
        }
    }
}

/// Program Files\VANTA.
pub fn default_dir() -> PathBuf {
    std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Program Files"))
        .join("VANTA")
}

/// A folder VANTA may be installed into: a full path on a drive, with a
/// folder of its own (never a drive's root or Windows' own folder).
pub fn safe_dir(dir: &Path) -> bool {
    let text = dir.to_string_lossy();
    let on_drive = text.len() > 3
        && text.as_bytes()[1] == b':'
        && text.as_bytes()[2] == b'\\'
        && text.as_bytes()[0].is_ascii_alphabetic();
    let own_folder = dir
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .count()
        >= 1;
    let windows = std::env::var_os("SystemRoot").map(PathBuf::from);
    let in_windows = windows.is_some_and(|w| {
        text.to_ascii_lowercase()
            .starts_with(&w.to_string_lossy().to_ascii_lowercase())
    });
    let plain = !text.contains("..") && !text.contains(['"', '<', '>', '|', '?', '*']);
    on_drive && own_folder && !in_windows && plain
}

/// One thing the installer does, in the order it does them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Stop,
    Files,
    Driver,
    Saving,
    Service,
    Start,
    Register,
    Shortcuts,
}

impl Step {
    /// What the progress line says while this runs.
    pub fn label(self) -> &'static str {
        match self {
            Step::Stop => "Closing VANTA…",
            Step::Files => "Copying files…",
            Step::Driver => "Setting up the processor's sensor driver…",
            Step::Saving => "Allowing clips to be saved…",
            Step::Service => "Starting the frame rate service…",
            Step::Start => "Setting VANTA to start without asking…",
            Step::Register => "Telling Windows VANTA is here…",
            Step::Shortcuts => "Adding shortcuts…",
        }
    }
}

/// The steps these choices need.
pub fn install_steps(o: &Options) -> Vec<Step> {
    let mut steps = vec![Step::Stop, Step::Files, Step::Driver];
    if o.allow_saving {
        steps.push(Step::Saving);
    }
    steps.extend([Step::Service, Step::Start, Step::Register, Step::Shortcuts]);
    steps
}

/// The files the installer carries.
pub struct Payload(zip::ZipArchive<std::fs::File>);

impl Payload {
    /// The zip at the end of this program (or the one a development build
    /// was pointed at).
    pub fn open() -> Result<Self, String> {
        let from = if cfg!(debug_assertions) {
            std::env::var_os("VANTA_SETUP_FROM").map(PathBuf::from)
        } else {
            None
        };
        let path = match from {
            Some(p) => p,
            None => std::env::current_exe().map_err(|e| e.to_string())?,
        };
        Self::from_file(&path)
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let zip =
            zip::ZipArchive::new(file).map_err(|_| "this installer carries no files".to_owned())?;
        let mut payload = Self(zip);
        for name in FILES {
            if payload.0.by_name(name).is_err() {
                return Err(format!("the installer is missing {name}"));
            }
        }
        Ok(payload)
    }

    /// The version being installed.
    pub fn version(&mut self) -> String {
        let mut text = String::new();
        if let Ok(mut f) = self.0.by_name(VERSION_FILE) {
            let _ = f.read_to_string(&mut text);
        }
        let text = text.trim();
        if text.is_empty() {
            crate::update_check::APP_VERSION.to_owned()
        } else {
            text.to_owned()
        }
    }

    pub fn has(&mut self, name: &str) -> bool {
        self.0.by_name(name).is_ok()
    }

    /// Writes one file out. A file in use (the taskbar engine while
    /// Explorer has it) is moved aside first: a loaded file can be renamed
    /// but not replaced.
    fn extract(&mut self, name: &str, to: &Path) -> Result<(), String> {
        let mut entry = self.0.by_name(name).map_err(|e| e.to_string())?;
        let new = to.with_extension("new");
        {
            let mut out = std::fs::File::create(&new).map_err(|e| format!("{name}: {e}"))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| format!("{name}: {e}"))?;
        }
        if to.exists() && std::fs::remove_file(to).is_err() {
            let aside = to.with_extension(format!("{}.old", std::process::id()));
            std::fs::rename(to, &aside).map_err(|e| format!("{name} is in use: {e}"))?;
            delete_at_restart(&aside);
        }
        std::fs::rename(&new, to).map_err(|e| format!("{name}: {e}"))
    }
}

fn system32(program: &str) -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"))
        .join("System32")
        .join(program)
}

/// Runs a Windows tool without a window and waits. Its exit code, or -1.
fn run(program: &str, args: &[&str]) -> i32 {
    Command::new(system32(program))
        .args(args)
        .creation_flags(NO_WINDOW)
        .status()
        .ok()
        .and_then(|s| s.code())
        .unwrap_or(-1)
}

fn stop_everything() {
    for name in PROGRAMS {
        run("taskkill.exe", &["/F", "/IM", name]);
    }
    run("sc.exe", &["stop", "vanta-fps"]);
    // The sensor service of earlier versions.
    run(
        "sc.exe",
        &["failure", "vanta-service", "reset=", "0", "actions=", ""],
    );
    run("sc.exe", &["stop", "vanta-service"]);
    run("taskkill.exe", &["/F", "/IM", "vanta-service.exe"]);
    std::thread::sleep(std::time::Duration::from_millis(1200));
    run("taskkill.exe", &["/F", "/IM", "vanta-fps.exe"]);
}

fn remove_old_tasks() {
    for task in [
        "VANTA\\LibreHardwareMonitor",
        "TztRig\\LibreHardwareMonitor",
        "LibreHardwareMonitor",
    ] {
        run("schtasks.exe", &["/Delete", "/TN", task, "/F"]);
    }
}

/// What the install wrote down for a later look (ProgramData).
fn write_log(lines: &[String]) {
    let Some(base) = std::env::var_os("ProgramData").map(PathBuf::from) else {
        return;
    };
    let dir = base.join("com.vanta.app");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("vanta-install.log"), lines.join("\r\n"));
}

/// Puts VANTA on the PC. `on` hears each step as it starts, with how many
/// there are.
pub fn install(
    o: &Options,
    payload: &mut Payload,
    on: &mut dyn FnMut(Step, usize, usize),
) -> Result<(), String> {
    if !safe_dir(&o.dir) {
        return Err("VANTA can't be installed into that folder".to_owned());
    }
    let steps = install_steps(o);
    let version = payload.version();
    let mut log = vec![
        format!("version={version}"),
        format!("install_dir={}", o.dir.display()),
    ];
    for (i, step) in steps.iter().enumerate() {
        on(*step, i, steps.len());
        match step {
            Step::Stop => {
                stop_everything();
                remove_old_tasks();
            }
            Step::Files => {
                std::fs::create_dir_all(&o.dir).map_err(|e| e.to_string())?;
                for name in GONE {
                    let _ = std::fs::remove_file(o.dir.join(name));
                }
                for old in ["pawnio", "lhm"] {
                    let _ = std::fs::remove_dir_all(o.dir.join(old));
                }
                for name in FILES {
                    payload.extract(name, &o.dir.join(name))?;
                }
                // The uninstaller is this very program, carried without
                // the files (or, failing that, copied whole).
                let to = o.dir.join(UNINSTALLER);
                if payload.has(UNINSTALLER) {
                    payload.extract(UNINSTALLER, &to)?;
                } else if let Ok(me) = std::env::current_exe() {
                    if me != to {
                        let _ = std::fs::copy(&me, &to);
                    }
                }
            }
            Step::Driver => {
                let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
                    .create_subkey(KEY)
                    .map_err(|e| e.to_string())?
                    .0;
                if o.cpu_driver && payload.has(DRIVER) {
                    let _ = key.delete_value("NoCpuDriver");
                    let temp = std::env::temp_dir().join(format!("vanta-{}", std::process::id()));
                    let _ = std::fs::create_dir_all(&temp);
                    let setup = temp.join(DRIVER);
                    payload.extract(DRIVER, &setup)?;
                    let code = Command::new(&setup)
                        .args(["-install", "-silent"])
                        .creation_flags(NO_WINDOW)
                        .status()
                        .ok()
                        .and_then(|s| s.code())
                        .unwrap_or(-1);
                    log.push(format!("pawnio_exit={code}"));
                    let _ = std::fs::remove_dir_all(&temp);
                } else {
                    // Remembered for later updates; a driver already on the
                    // PC is left alone (other tools may share it).
                    let _ = key.set_value("NoCpuDriver", &1u32);
                    log.push("pawnio_exit=not chosen".to_owned());
                }
                log.push(format!(
                    "pawnio_service_query_exit={}",
                    run("sc.exe", &["query", "PawnIO"])
                ));
            }
            Step::Saving => {
                let program = o.dir.join("vanta-capture.exe");
                let command = format!(
                    "try {{ Add-MpPreference -ControlledFolderAccessAllowedApplications '{}' -ErrorAction Stop }} catch {{}}",
                    program.display()
                );
                Command::new(system32("WindowsPowerShell\\v1.0\\powershell.exe"))
                    .args(["-NoProfile", "-NonInteractive", "-Command", &command])
                    .creation_flags(NO_WINDOW)
                    .status()
                    .ok();
            }
            Step::Service => {
                run("sc.exe", &["delete", "vanta-service"]);
                run("sc.exe", &["delete", "vanta-fps"]);
                std::thread::sleep(std::time::Duration::from_millis(500));
                let bin = format!("\"{}\"", o.dir.join("vanta-fps.exe").display());
                run(
                    "sc.exe",
                    &[
                        "create",
                        "vanta-fps",
                        "binPath=",
                        &bin,
                        "start=",
                        "auto",
                        "obj=",
                        "LocalSystem",
                        "displayname=",
                        "VANTA FPS",
                    ],
                );
                run(
                    "sc.exe",
                    &[
                        "description",
                        "vanta-fps",
                        "Measures the frame rate of games for the VANTA overlay.",
                    ],
                );
                run(
                    "sc.exe",
                    &[
                        "failure",
                        "vanta-fps",
                        "reset=",
                        "60",
                        "actions=",
                        "restart/5000/restart/10000/restart/30000",
                    ],
                );
                run("sc.exe", &["start", "vanta-fps"]);
            }
            Step::Start => {
                Command::new(o.dir.join("vanta.exe"))
                    .arg("--register-task")
                    .creation_flags(NO_WINDOW)
                    .status()
                    .ok();
            }
            Step::Register => {
                let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
                let dir = o.dir.to_string_lossy().to_string();
                let key = hklm.create_subkey(KEY).map_err(|e| e.to_string())?.0;
                key.set_value("InstallDir", &dir)
                    .map_err(|e| e.to_string())?;
                key.set_value("Version", &version)
                    .map_err(|e| e.to_string())?;
                let un = hklm
                    .create_subkey(UNINSTALL_KEY)
                    .map_err(|e| e.to_string())?
                    .0;
                let text = [
                    ("DisplayName", "VANTA".to_owned()),
                    ("DisplayVersion", version.clone()),
                    (
                        "UninstallString",
                        format!("\"{}\"", o.dir.join(UNINSTALLER).display()),
                    ),
                    ("DisplayIcon", o.dir.join("vanta.exe").display().to_string()),
                    ("InstallLocation", dir.clone()),
                    ("Publisher", "3zT".to_owned()),
                ];
                for (name, value) in text {
                    un.set_value(name, &value).map_err(|e| e.to_string())?;
                }
                for name in ["NoModify", "NoRepair"] {
                    un.set_value(name, &1u32).map_err(|e| e.to_string())?;
                }
            }
            Step::Shortcuts => {
                let app = o.dir.join("vanta.exe");
                if let Some(folder) = start_menu() {
                    let _ = std::fs::create_dir_all(&folder);
                    shortcut(&folder.join("VANTA.lnk"), &app, &o.dir);
                    shortcut(
                        &folder.join("Uninstall VANTA.lnk"),
                        &o.dir.join(UNINSTALLER),
                        &o.dir,
                    );
                }
                if let Some(link) = desktop_link() {
                    let _ = std::fs::remove_file(&link);
                    if o.desktop_shortcut {
                        shortcut(&link, &app, &o.dir);
                    }
                }
            }
        }
    }
    write_log(&log);
    Ok(())
}

/// One thing the uninstaller does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    Stop,
    Windows,
    Services,
    Traces,
    Files,
}

impl Removal {
    pub fn label(self) -> &'static str {
        match self {
            Removal::Stop => "Closing VANTA…",
            Removal::Windows => "Putting Windows back as it was…",
            Removal::Services => "Removing the service and the start-up task…",
            Removal::Traces => "Removing shortcuts and settings in Windows…",
            Removal::Files => "Removing files…",
        }
    }
}

pub fn removal_steps(restore_windows: bool) -> Vec<Removal> {
    let mut steps = vec![Removal::Stop];
    if restore_windows {
        steps.push(Removal::Windows);
    }
    steps.extend([Removal::Services, Removal::Traces, Removal::Files]);
    steps
}

/// Takes VANTA off the PC. Only files VANTA put there are deleted, and its
/// folder only if nothing else is left in it. With `restore_windows`,
/// everything VANTA changed in Windows is put back first.
pub fn uninstall(
    dir: &Path,
    restore_windows: bool,
    on: &mut dyn FnMut(Removal, usize, usize),
) -> Result<(), String> {
    if !safe_dir(dir) || !dir.join("vanta.exe").exists() && !dir.join(UNINSTALLER).exists() {
        return Err("VANTA was not found in that folder".to_owned());
    }
    let steps = removal_steps(restore_windows);
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    for (i, step) in steps.iter().enumerate() {
        on(*step, i, steps.len());
        match step {
            Removal::Stop => {
                run("schtasks.exe", &["/End", "/TN", "VANTA\\Run"]);
                stop_everything();
            }
            Removal::Windows => {
                if let Some(data) = crate::windows::aesthetics_page::data_dir() {
                    let _ = crate::system_reset::reset_windows(&data);
                }
            }
            Removal::Services => {
                run("schtasks.exe", &["/Delete", "/TN", "VANTA\\Run", "/F"]);
                run("sc.exe", &["delete", "vanta-service"]);
                run("sc.exe", &["delete", "vanta-fps"]);
                remove_old_tasks();
            }
            Removal::Traces => {
                // The folder menu entries and the dock's start with Windows.
                for path in [
                    "Software\\Classes\\Directory\\shell\\vanta",
                    "Software\\Classes\\Drive\\shell\\vanta",
                    "Software\\Classes\\CLSID\\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}",
                    "Software\\Classes\\AppUserModelId\\com.vanta.app",
                    KEY,
                ] {
                    let _ = hkcu.delete_subkey_all(path);
                }
                if let Ok(run_key) = hkcu.open_subkey_with_flags(
                    "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                    winreg::enums::KEY_SET_VALUE,
                ) {
                    let _ = run_key.delete_value("VANTA Dock");
                }
                let _ = hklm.delete_subkey_all(UNINSTALL_KEY);
                let _ = hklm.delete_subkey_all(KEY);
                let _ = hklm.delete_subkey_all(
                    "SOFTWARE\\Microsoft\\Windows\\Windows Error Reporting\\LocalDumps\\vanta-service.exe",
                );
                if let Some(folder) = start_menu() {
                    let _ = std::fs::remove_file(folder.join("VANTA.lnk"));
                    let _ = std::fs::remove_file(folder.join("Uninstall VANTA.lnk"));
                    let _ = std::fs::remove_dir(&folder);
                }
                if let Some(link) = desktop_link() {
                    let _ = std::fs::remove_file(link);
                }
            }
            Removal::Files => {
                for name in FILES.iter().chain(GONE).chain(&[UNINSTALLER]) {
                    let file = dir.join(name);
                    if file.exists() && std::fs::remove_file(&file).is_err() {
                        delete_at_restart(&file);
                    }
                }
                if let Ok(entries) = std::fs::read_dir(dir) {
                    for e in entries.flatten() {
                        let name = e.file_name().to_string_lossy().to_string();
                        // What an update moved aside while it was in use.
                        if name.starts_with("vanta_shell.")
                            && name.ends_with(".old")
                            && std::fs::remove_file(e.path()).is_err()
                        {
                            delete_at_restart(&e.path());
                        }
                    }
                }
                let _ = std::fs::remove_dir_all(dir.join("pawnio"));
                // Only when empty: nothing of the person's is ever swept away.
                if std::fs::remove_dir(dir).is_err() {
                    delete_at_restart(dir);
                }
            }
        }
    }
    Ok(())
}

/// The Start menu folder for everyone on the PC.
fn start_menu() -> Option<PathBuf> {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_CommonPrograms).map(|p| p.join("VANTA"))
}

/// Where the desktop shortcut goes.
fn desktop_link() -> Option<PathBuf> {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_Desktop).map(|p| p.join("VANTA.lnk"))
}

/// Writes a shortcut to `target`. False when Windows would not make it.
#[allow(unsafe_code)]
fn shortcut(link: &Path, target: &Path, folder: &Path) -> bool {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let (to, dir, at) = (
        wide(&target.to_string_lossy()),
        wide(&folder.to_string_lossy()),
        wide(&link.to_string_lossy()),
    );
    // SAFETY: COM is set up for this thread and balanced below when that
    // succeeded; every string is NUL-terminated and outlives its call.
    unsafe {
        let ready = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let made = (|| {
            let shell: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            shell.SetPath(PCWSTR(to.as_ptr())).ok()?;
            shell.SetWorkingDirectory(PCWSTR(dir.as_ptr())).ok()?;
            let file: IPersistFile = shell.cast().ok()?;
            file.Save(PCWSTR(at.as_ptr()), true).ok()
        })()
        .is_some();
        if ready {
            CoUninitialize();
        }
        made
    }
}

/// A file still in use goes when Windows next starts.
#[allow(unsafe_code)]
fn delete_at_restart(path: &Path) {
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
    let w = wide(&path.to_string_lossy());
    // SAFETY: `w` is NUL-terminated and outlives the call; no new name
    // means "delete".
    let _ = unsafe {
        MoveFileExW(
            windows::core::PCWSTR(w.as_ptr()),
            windows::core::PCWSTR::null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        )
    };
}

/// Starts VANTA as the person at the desktop, not as the administrator who
/// approved the install (on a shared PC that may be someone else): with
/// the desktop shell's own token, or plainly when there is no shell to ask.
pub fn launch(dir: &Path, args: &[String]) {
    let app = dir.join("vanta.exe");
    if !launch_as_desktop_user(&app, dir, args) {
        let _ = Command::new(&app).args(args).current_dir(dir).spawn();
    }
}

#[allow(unsafe_code)]
fn launch_as_desktop_user(app: &Path, dir: &Path, args: &[String]) -> bool {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        DuplicateTokenEx, SecurityImpersonation, TokenPrimary, TOKEN_ADJUST_DEFAULT,
        TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{
        CreateProcessWithTokenW, OpenProcess, OpenProcessToken, LOGON_WITH_PROFILE,
        PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_QUERY_INFORMATION, STARTUPINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

    let mut line = format!("\"{}\"", app.display());
    for a in args {
        line.push(' ');
        line.push_str(a);
    }
    let (app_w, dir_w, mut line_w) = (
        wide(&app.to_string_lossy()),
        wide(&dir.to_string_lossy()),
        wide(&line),
    );
    // SAFETY: every handle opened here is closed here; the strings are
    // NUL-terminated and outlive the calls; the structures are zeroed and
    // sized as Windows asks.
    unsafe {
        let shell = GetShellWindow();
        if shell.is_invalid() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(shell, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_INFORMATION, false, pid) else {
            return false;
        };
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_DUPLICATE, &mut token).is_ok();
        let _ = CloseHandle(process);
        if !opened {
            return false;
        }
        let mut primary = HANDLE::default();
        let copied = DuplicateTokenEx(
            token,
            TOKEN_QUERY
                | TOKEN_ASSIGN_PRIMARY
                | TOKEN_DUPLICATE
                | TOKEN_ADJUST_DEFAULT
                | TOKEN_ADJUST_SESSIONID,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut primary,
        )
        .is_ok();
        let _ = CloseHandle(token);
        if !copied {
            return false;
        }
        let startup = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut made = PROCESS_INFORMATION::default();
        let started = CreateProcessWithTokenW(
            primary,
            LOGON_WITH_PROFILE,
            PCWSTR(app_w.as_ptr()),
            Some(PWSTR(line_w.as_mut_ptr())),
            PROCESS_CREATION_FLAGS(0),
            None,
            PCWSTR(dir_w.as_ptr()),
            &startup,
            &mut made,
        )
        .is_ok();
        let _ = CloseHandle(primary);
        if started {
            let _ = CloseHandle(made.hProcess);
            let _ = CloseHandle(made.hThread);
        }
        started
    }
}

/// Starts this program again as administrator with the same arguments.
/// False when the person said no.
#[allow(unsafe_code)]
pub fn start_elevated(args: &[String]) -> bool {
    let Ok(me) = std::env::current_exe() else {
        return false;
    };
    let me_w = wide(&me.to_string_lossy());
    let line = args
        .iter()
        .map(|a| {
            if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let line_w = wide(&line);
    // SAFETY: both strings are NUL-terminated and outlive the call.
    let result = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::w!("runas"),
            windows::core::PCWSTR(me_w.as_ptr()),
            windows::core::PCWSTR(line_w.as_ptr()),
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    }
    .0 as usize;
    result > 32
}

/// The uninstaller can't delete the folder it runs from: it carries on
/// from a copy in the temporary folder. True when that copy was started
/// (this one should then end).
pub fn continue_from_temp(dir: &Path, more: &[String]) -> bool {
    let Ok(me) = std::env::current_exe() else {
        return false;
    };
    if !me.starts_with(dir) {
        return false;
    }
    let copy = std::env::temp_dir().join(format!("vanta-uninstall-{}.exe", std::process::id()));
    if std::fs::copy(&me, &copy).is_err() {
        return false;
    }
    delete_at_restart(&copy);
    let mut args = vec![
        "--uninstall".to_owned(),
        "--dir".to_owned(),
        dir.to_string_lossy().to_string(),
    ];
    args.extend(more.iter().cloned());
    Command::new(&copy).args(&args).spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Options {
        Options {
            dir: PathBuf::from("C:\\Program Files\\VANTA"),
            desktop_shortcut: true,
            cpu_driver: true,
            allow_saving: false,
            update: false,
        }
    }

    #[test]
    fn only_a_folder_of_its_own_is_installed_into() {
        assert!(safe_dir(Path::new("C:\\Program Files\\VANTA")));
        assert!(safe_dir(Path::new("D:\\Apps\\VANTA")));
        assert!(!safe_dir(Path::new("C:\\")));
        assert!(!safe_dir(Path::new("VANTA")));
        assert!(!safe_dir(Path::new("\\\\server\\share\\VANTA")));
        assert!(!safe_dir(Path::new("C:\\Program Files\\..\\Windows\\x")));
        assert!(!safe_dir(Path::new("C:\\Apps\\a\"b")));
        if let Some(w) = std::env::var_os("SystemRoot") {
            assert!(!safe_dir(&PathBuf::from(w).join("System32")));
        }
    }

    #[test]
    fn saving_into_protected_folders_is_a_step_only_when_chosen() {
        let mut o = options();
        assert!(!install_steps(&o).contains(&Step::Saving));
        o.allow_saving = true;
        let steps = install_steps(&o);
        assert!(steps.contains(&Step::Saving));
        // Files are copied after VANTA is closed and before anything uses them.
        let at = |s: Step| steps.iter().position(|x| *x == s).unwrap_or(usize::MAX);
        assert!(at(Step::Stop) < at(Step::Files));
        assert!(at(Step::Files) < at(Step::Service));
        assert!(at(Step::Files) < at(Step::Start));
    }

    #[test]
    fn windows_is_put_back_before_anything_is_removed() {
        assert!(!removal_steps(false).contains(&Removal::Windows));
        let steps = removal_steps(true);
        let at = |s: Removal| steps.iter().position(|x| *x == s).unwrap_or(usize::MAX);
        assert!(at(Removal::Windows) < at(Removal::Traces));
        assert!(at(Removal::Windows) < at(Removal::Files));
        assert_eq!(steps.last(), Some(&Removal::Files));
    }

    #[test]
    fn a_payload_missing_a_file_is_refused() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("vanta-setup-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let make = |name: &str, files: &[&str]| {
            let path = dir.join(name);
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            for f in files {
                zip.start_file(*f, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(b"x").unwrap();
            }
            zip.finish().unwrap();
            path
        };
        let short = make("short.zip", &FILES[..3]);
        assert!(Payload::from_file(&short).is_err());
        let mut all: Vec<&str> = FILES.to_vec();
        all.push(VERSION_FILE);
        let whole = make("whole.zip", &all);
        let mut payload = Payload::from_file(&whole).expect("a whole payload opens");
        assert_eq!(payload.version(), "x");
        assert!(!payload.has(DRIVER));
        // Written out next to where it goes, then moved into place.
        let to = dir.join("out").join("vanta.exe");
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        payload.extract("vanta.exe", &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"x");
        // As it ships: the zip sits after the installer's own bytes.
        let mut carried = vec![0x4d_u8; 70_000];
        carried.extend(std::fs::read(&whole).unwrap());
        let packed = dir.join("packed.exe");
        std::fs::write(&packed, carried).unwrap();
        let mut payload = Payload::from_file(&packed).expect("a carried payload opens");
        payload.extract("vanta.exe", &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"x");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
