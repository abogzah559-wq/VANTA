//! Startup (`07` P7): what starts with Windows, as Task Manager's Startup
//! apps page and Settings' Startup page read it, and what each one used
//! the last time the person signed in.
//!
//! All of it is read without rights:
//! - the Run keys (the person's; the machine's, for 64- and 32-bit
//!   programs) and the Startup folders (the person's, every user's), each
//!   on or off as Windows' `Explorer\StartupApproved` says: what Task
//!   Manager and Settings write there, an even first byte on, an odd one
//!   off, no value on;
//! - the scheduled tasks that run at sign-in or when Windows starts,
//!   Windows' own (under `\Microsoft\`) left out, on or off as the task is;
//! - the services set to start with Windows, Windows' own (a program in
//!   the Windows folder) left out.
//!
//! The impact is Windows' own measure, taken by VANTA: Windows counts the
//! processor time and the disk use of what starts in the 90 seconds after
//! sign-in (its `StartupInfo` files, which only administrators may read)
//! and puts each program in Microsoft's bands ([`impact`]). [`attribute`]
//! counts, at the end of those 90 seconds, the processor time and the
//! bytes read and written of each entry's program and of what it started.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Seconds after sign-in that Windows measures what starts.
pub const WINDOW_SECS: u64 = 90;

/// FILETIME ticks (100 ns) in a second.
pub const TICKS: u64 = 10_000_000;

/// Where Task Manager and Settings say whether an entry runs.
pub const APPROVED_RUN: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// The same for the machine's 32-bit programs' Run key.
pub const APPROVED_RUN32: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32";
/// The same for the Startup folders.
pub const APPROVED_FOLDER: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";

/// Where an entry is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Place {
    /// The person's Run key.
    UserRun,
    /// The machine's Run key.
    MachineRun,
    /// The machine's Run key for 32-bit programs (`WOW6432Node`).
    MachineRun32,
    /// The person's Startup folder.
    UserFolder,
    /// Every user's Startup folder.
    CommonFolder,
    /// A scheduled task that runs at sign-in or when Windows starts.
    Task,
    /// A service that starts with Windows.
    Service,
}

impl Place {
    pub fn key(self) -> &'static str {
        match self {
            Place::UserRun => "user-run",
            Place::MachineRun => "machine-run",
            Place::MachineRun32 => "machine-run32",
            Place::UserFolder => "user-folder",
            Place::CommonFolder => "common-folder",
            Place::Task => "task",
            Place::Service => "service",
        }
    }

    pub fn from_key(key: &str) -> Option<Place> {
        [
            Place::UserRun,
            Place::MachineRun,
            Place::MachineRun32,
            Place::UserFolder,
            Place::CommonFolder,
            Place::Task,
            Place::Service,
        ]
        .into_iter()
        .find(|p| p.key() == key)
    }

    /// Where Windows keeps its on or off: the machine's (else the
    /// person's) key. None: a task or a service, on or off in itself.
    pub fn approved(self) -> Option<(bool, &'static str)> {
        match self {
            Place::UserRun => Some((false, APPROVED_RUN)),
            Place::MachineRun => Some((true, APPROVED_RUN)),
            Place::MachineRun32 => Some((true, APPROVED_RUN32)),
            Place::UserFolder => Some((false, APPROVED_FOLDER)),
            Place::CommonFolder => Some((true, APPROVED_FOLDER)),
            Place::Task | Place::Service => None,
        }
    }
}

/// Something that starts with Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub place: Place,
    /// The Run value's name, the file's name, the task's path, the
    /// service's name: what the entry is known by where it is kept.
    pub name: String,
    /// What runs: the command line, the shortcut's target, the task's
    /// action, the service's program.
    pub command: String,
    /// The program's file, when it can be told.
    pub program: Option<PathBuf>,
    /// The name Windows gives it, when it has one (a task's, a service's).
    pub label: Option<String>,
    /// Whether it starts with Windows now.
    pub on: bool,
    /// A service that starts a little after the others ("Automatic
    /// (Delayed Start)"): kept so when it is turned on again.
    pub delayed: bool,
}

impl Entry {
    /// The entry's identity: its place and its name.
    pub fn id(&self) -> String {
        format!("{}:{}", self.place.key(), self.name)
    }
}

/// Whether Windows' `StartupApproved` value says on: none, or an even
/// first byte (02 and 06 as Windows writes them); odd is off.
pub fn approved_on(value: Option<&[u8]>) -> bool {
    value.and_then(|b| b.first()).is_none_or(|b| b % 2 == 0)
}

/// The `StartupApproved` value Task Manager writes: 02 and nothing more
/// for on; 03 and when it was turned off (a FILETIME) for off.
pub fn approved_value(on: bool, now: u64) -> [u8; 12] {
    let mut v = [0u8; 12];
    if on {
        v[0] = 2;
    } else {
        v[0] = 3;
        v[4..].copy_from_slice(&now.to_le_bytes());
    }
    v
}

/// `text` with each `%NAME%` that `var` knows put in.
pub fn expand(text: &str, var: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match var(&after[..end]) {
                Some(value) => {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                }
                None => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The program a command line runs: the quoted first part, else up to
/// ".exe" (paths with spaces are often left unquoted), else the first
/// word.
pub fn program(command: &str) -> Option<PathBuf> {
    let c = command.trim();
    if let Some(quoted) = c.strip_prefix('"') {
        let end = quoted.find('"').unwrap_or(quoted.len());
        let p = quoted[..end].trim();
        return (!p.is_empty()).then(|| PathBuf::from(p));
    }
    let lower = c.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(".exe") {
        let end = from + i + 4;
        if lower[end..].is_empty() || lower[end..].starts_with(char::is_whitespace) {
            return Some(PathBuf::from(&c[..end]));
        }
        from = end;
    }
    c.split_whitespace().next().map(PathBuf::from)
}

/// Whether `program` is Windows' own: in the Windows folder, or written
/// as Windows writes its own drivers and services' paths.
pub fn windows_own(program: &Path, windows: &Path) -> bool {
    let text = program.to_string_lossy().to_ascii_lowercase();
    if text.starts_with(r"\systemroot\") || text.starts_with(r"system32\") {
        return true;
    }
    let mut parts = program.components();
    windows.components().all(|w| {
        parts
            .next()
            .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(w.as_os_str()))
    })
}

/// Whether `program` is Microsoft Defender's, a part of Windows that lies
/// outside its folder: in the programs' or the programs' data's, given as
/// `beside`.
pub fn defenders(program: &Path, beside: &[PathBuf]) -> bool {
    let text = program.to_string_lossy().to_ascii_lowercase();
    beside.iter().any(|folder| {
        let folder = folder.to_string_lossy().to_ascii_lowercase();
        text.strip_prefix(folder.trim_end_matches('\\'))
            .and_then(|rest| rest.strip_prefix('\\'))
            .map(|rest| rest.strip_prefix(r"microsoft\").unwrap_or(rest))
            .is_some_and(|rest| rest.starts_with("windows defender"))
    })
}

/// What a program used at sign-in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Use {
    /// Processor time, in milliseconds.
    pub cpu_ms: u64,
    /// Bytes read and written.
    pub io: u64,
}

/// Microsoft's bands for an app's startup impact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Impact {
    /// Less than 300 ms of processor time and less than 300 KB of disk.
    Low,
    /// 300 ms to 1 s of processor time, or 300 KB to 3 MB of disk.
    Medium,
    /// More than 1 s of processor time, or more than 3 MB of disk.
    High,
}

/// `u`'s band.
pub fn impact(u: Use) -> Impact {
    const KB: u64 = 1024;
    if u.cpu_ms > 1000 || u.io > 3 * KB * KB {
        Impact::High
    } else if u.cpu_ms >= 300 || u.io >= 300 * KB {
        Impact::Medium
    } else {
        Impact::Low
    }
}

/// A process as the measure sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    pub image: Option<PathBuf>,
    /// When it started (FILETIME).
    pub created: u64,
    pub used: Use,
}

/// What each entry's program, and what it started, used: the processes
/// of the entry's program that started between `from` (sign-in) and
/// `until` (90 s later), a service's own process whenever it started, and
/// every process they started before `until`. An entry none of whose
/// processes runs is not measured.
pub fn attribute(
    entries: &[Entry],
    service_pids: &BTreeMap<String, u32>,
    procs: &[Proc],
    from: u64,
    until: u64,
) -> BTreeMap<String, Use> {
    let mut out = BTreeMap::new();
    for e in entries {
        let roots: Vec<&Proc> = match e.place {
            Place::Service => service_pids
                .get(&e.name)
                .and_then(|pid| procs.iter().find(|p| p.pid == *pid && p.created <= until))
                .into_iter()
                .collect(),
            _ => {
                let Some(program) = &e.program else {
                    continue;
                };
                procs
                    .iter()
                    .filter(|p| p.created >= from && p.created <= until)
                    .filter(|p| p.image.as_ref().is_some_and(|i| same_file(i, program)))
                    .collect()
            }
        };
        if roots.is_empty() {
            continue;
        }
        // The roots and what they started, each counted once.
        let mut counted: BTreeMap<u32, u64> = roots.iter().map(|p| (p.pid, p.created)).collect();
        loop {
            let more: Vec<(u32, u64)> = procs
                .iter()
                .filter(|p| !counted.contains_key(&p.pid) && p.created <= until)
                .filter(|p| {
                    counted
                        .get(&p.parent)
                        .is_some_and(|parent| p.created >= *parent)
                })
                .map(|p| (p.pid, p.created))
                .collect();
            if more.is_empty() {
                break;
            }
            counted.extend(more);
        }
        let pids: BTreeSet<u32> = counted.into_keys().collect();
        let used = procs
            .iter()
            .filter(|p| pids.contains(&p.pid))
            .fold(Use::default(), |a, p| Use {
                cpu_ms: a.cpu_ms + p.used.cpu_ms,
                io: a.io + p.used.io,
            });
        out.insert(e.id(), used);
    }
    out
}

fn same_file(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

#[cfg(windows)]
pub use self::windows::{entries, logon, now, processes, service_pids, startup_service};

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use super::{approved_on, defenders, expand, program, windows_own, Entry, Place, Proc, Use};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use windows::core::{Interface, BSTR, GUID, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, FILETIME, HANDLE};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, STGM_READ,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW, HKEY,
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
        REG_EXPAND_SZ, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
    };
    use windows::Win32::System::RemoteDesktop::{
        WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfo, WTSINFOW, WTS_CURRENT_SESSION,
    };
    use windows::Win32::System::Services::{
        CloseServiceHandle, EnumServicesStatusExW, OpenSCManagerW, OpenServiceW,
        QueryServiceConfig2W, QueryServiceConfigW, ENUM_SERVICE_STATUS_PROCESSW,
        QUERY_SERVICE_CONFIGW, SC_ENUM_PROCESS_INFO, SC_HANDLE, SC_MANAGER_ENUMERATE_SERVICE,
        SERVICE_AUTO_START, SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
        SERVICE_DELAYED_AUTO_START_INFO, SERVICE_QUERY_CONFIG, SERVICE_STATE_ALL, SERVICE_WIN32,
    };
    use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows::Win32::System::TaskScheduler::{
        IExecAction, ITaskFolder, ITaskService, TaskScheduler, TASK_ACTION_EXEC, TASK_ACTION_TYPE,
        TASK_ENUM_HIDDEN, TASK_TRIGGER_BOOT, TASK_TRIGGER_LOGON, TASK_TRIGGER_TYPE2,
    };
    use windows::Win32::System::Threading::{
        GetProcessIoCounters, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW,
        IO_COUNTERS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::System::Variant::{VARIANT, VT_I4};
    use windows::Win32::UI::Shell::{
        FOLDERID_CommonStartup, FOLDERID_Startup, IShellLinkW, SHGetKnownFolderPath, ShellLink,
        KF_FLAG_DEFAULT,
    };

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    /// COM on this thread for as long as it lives, when it was not there.
    struct Com(bool);

    impl Com {
        fn new() -> Com {
            // SAFETY: paired with `CoUninitialize` when this call made it.
            Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: COM was started on this thread by `new`.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// A registry key, closed when dropped.
    struct Key(HKEY);

    impl Key {
        fn open(root: HKEY, path: &str, view: REG_SAM_FLAGS) -> Option<Key> {
            let wide = wide(path);
            let mut k = HKEY::default();
            // SAFETY: a NUL-terminated path; an out-parameter.
            let r = unsafe {
                RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), None, KEY_READ | view, &mut k)
            };
            (r == ERROR_SUCCESS).then_some(Key(k))
        }

        /// Each value: its name, type and bytes.
        fn values(&self) -> Vec<(String, REG_VALUE_TYPE, Vec<u8>)> {
            let (mut count, mut name_max, mut data_max) = (0u32, 0u32, 0u32);
            // SAFETY: an open key; out-parameters.
            let r = unsafe {
                RegQueryInfoKeyW(
                    self.0,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(&mut count),
                    Some(&mut name_max),
                    Some(&mut data_max),
                    None,
                    None,
                )
            };
            if r != ERROR_SUCCESS {
                return Vec::new();
            }
            let mut out = Vec::new();
            for i in 0..count {
                let mut name = vec![0u16; name_max as usize + 1];
                let mut name_len = name.len() as u32;
                let mut data = vec![0u8; data_max as usize + 2];
                let mut data_len = data.len() as u32;
                let mut kind = REG_VALUE_TYPE::default();
                // SAFETY: the buffers and their lengths, as the key said.
                let r = unsafe {
                    RegEnumValueW(
                        self.0,
                        i,
                        Some(PWSTR(name.as_mut_ptr())),
                        &mut name_len,
                        None,
                        Some(&mut kind.0),
                        Some(data.as_mut_ptr()),
                        Some(&mut data_len),
                    )
                };
                if r != ERROR_SUCCESS {
                    continue;
                }
                data.truncate(data_len as usize);
                out.push((
                    String::from_utf16_lossy(&name[..name_len as usize]),
                    kind,
                    data,
                ));
            }
            out
        }

        /// One value's bytes.
        fn bytes(&self, name: &str) -> Option<Vec<u8>> {
            let wide = wide(name);
            let mut len = 0u32;
            // SAFETY: an open key; the size asked first.
            let r = unsafe {
                RegQueryValueExW(
                    self.0,
                    PCWSTR(wide.as_ptr()),
                    None,
                    None,
                    None,
                    Some(&mut len),
                )
            };
            if r != ERROR_SUCCESS {
                return None;
            }
            let mut data = vec![0u8; len as usize];
            // SAFETY: the buffer as long as Windows said.
            let r = unsafe {
                RegQueryValueExW(
                    self.0,
                    PCWSTR(wide.as_ptr()),
                    None,
                    None,
                    Some(data.as_mut_ptr()),
                    Some(&mut len),
                )
            };
            (r == ERROR_SUCCESS).then(|| {
                data.truncate(len as usize);
                data
            })
        }
    }

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: the key this value opened, closed once.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn text(data: &[u8]) -> String {
        let units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|u| *u != 0)
            .collect();
        String::from_utf16_lossy(&units)
    }

    fn var(name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn windows_dir() -> PathBuf {
        PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned()))
    }

    /// What starts with Windows; `services` are also listed when they no
    /// longer start with it (VANTA turned them off).
    pub fn entries(services: &[String]) -> Vec<Entry> {
        let _com = Com::new();
        let mut out = Vec::new();
        run(&mut out, HKEY_CURRENT_USER, KEY_WOW64_64KEY, Place::UserRun);
        run(
            &mut out,
            HKEY_LOCAL_MACHINE,
            KEY_WOW64_64KEY,
            Place::MachineRun,
        );
        run(
            &mut out,
            HKEY_LOCAL_MACHINE,
            KEY_WOW64_32KEY,
            Place::MachineRun32,
        );
        folder(&mut out, &FOLDERID_Startup, Place::UserFolder);
        folder(&mut out, &FOLDERID_CommonStartup, Place::CommonFolder);
        tasks(&mut out);
        self::services(&mut out, services);
        out
    }

    /// Whether Windows' `StartupApproved` says `name` in `place` is on.
    fn approved(place: Place, name: &str) -> bool {
        let Some((machine, key)) = place.approved() else {
            return true;
        };
        let root = if machine {
            HKEY_LOCAL_MACHINE
        } else {
            HKEY_CURRENT_USER
        };
        let value = Key::open(root, key, KEY_WOW64_64KEY).and_then(|k| k.bytes(name));
        approved_on(value.as_deref())
    }

    fn run(out: &mut Vec<Entry>, root: HKEY, view: REG_SAM_FLAGS, place: Place) {
        let Some(key) = Key::open(root, RUN, view) else {
            return;
        };
        for (name, kind, data) in key.values() {
            if kind != REG_SZ && kind != REG_EXPAND_SZ {
                continue;
            }
            let command = text(&data);
            if command.trim().is_empty() {
                continue;
            }
            out.push(Entry {
                place,
                program: program(&expand(&command, var)),
                on: approved(place, &name),
                name,
                command,
                label: None,
                delayed: false,
            });
        }
    }

    fn known(id: &GUID) -> Option<PathBuf> {
        // SAFETY: the string Windows gives is freed once, after it is
        // copied.
        unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let path = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            path.map(PathBuf::from)
        }
    }

    fn folder(out: &mut Vec<Entry>, id: &GUID, place: Place) {
        let Some(dir) = known(id) else {
            return;
        };
        let Ok(files) = std::fs::read_dir(&dir) else {
            return;
        };
        for f in files.flatten() {
            let path = f.path();
            if !path.is_file() {
                continue;
            }
            let name = f.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let is_link = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
            let target = if is_link { link_target(&path) } else { None };
            let program = if is_link {
                target.clone()
            } else {
                Some(path.clone())
            };
            out.push(Entry {
                place,
                command: target
                    .unwrap_or_else(|| path.clone())
                    .to_string_lossy()
                    .into_owned(),
                program,
                on: approved(place, &name),
                name,
                label: None,
                delayed: false,
            });
        }
    }

    /// A shortcut's target, as Explorer reads it.
    fn link_target(path: &Path) -> Option<PathBuf> {
        // SAFETY: COM objects released when dropped; the buffer and its
        // length.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let file: IPersistFile = link.cast().ok()?;
            let wide = wide(&path.to_string_lossy());
            file.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
            let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            (len > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len])))
        }
    }

    /// A 1-based index for a collection.
    fn index(i: i32) -> VARIANT {
        let mut v = VARIANT::default();
        // SAFETY: a VARIANT holding a 4-byte integer, which needs no
        // clearing.
        unsafe {
            let inner = &mut *v.Anonymous.Anonymous;
            inner.vt = VT_I4;
            inner.Anonymous.lVal = i;
        }
        v
    }

    fn tasks(out: &mut Vec<Entry>) {
        // SAFETY: COM objects released when dropped; empty VARIANTs for
        // this computer and this account.
        let root = unsafe {
            let Ok(service) =
                CoCreateInstance::<_, ITaskService>(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
            else {
                return;
            };
            let none = VARIANT::default();
            if service.Connect(&none, &none, &none, &none).is_err() {
                return;
            }
            let Ok(root) = service.GetFolder(&BSTR::from(r"\")) else {
                return;
            };
            root
        };
        walk(out, &root);
    }

    fn walk(out: &mut Vec<Entry>, folder: &ITaskFolder) {
        // SAFETY: COM calls on live objects; collections are 1-based.
        unsafe {
            let path = folder.Path().map(|p| p.to_string()).unwrap_or_default();
            let lower = path.to_ascii_lowercase();
            if lower == r"\microsoft" || lower.starts_with(r"\microsoft\") {
                return;
            }
            if let Ok(tasks) = folder.GetTasks(TASK_ENUM_HIDDEN.0) {
                for i in 1..=tasks.Count().unwrap_or(0) {
                    let Ok(task) = tasks.get_Item(&index(i)) else {
                        continue;
                    };
                    let Ok(def) = task.Definition() else {
                        continue;
                    };
                    let Ok(triggers) = def.Triggers() else {
                        continue;
                    };
                    let mut n = 0;
                    let _ = triggers.Count(&mut n);
                    let starts = (1..=n).any(|t| {
                        triggers.get_Item(t).is_ok_and(|trigger| {
                            let mut kind = TASK_TRIGGER_TYPE2::default();
                            trigger.Type(&mut kind).is_ok()
                                && (kind == TASK_TRIGGER_LOGON || kind == TASK_TRIGGER_BOOT)
                        })
                    });
                    if !starts {
                        continue;
                    }
                    let mut command = String::new();
                    if let Ok(actions) = def.Actions() {
                        let mut n = 0;
                        let _ = actions.Count(&mut n);
                        for a in 1..=n {
                            let Ok(action) = actions.get_Item(a) else {
                                continue;
                            };
                            let mut kind = TASK_ACTION_TYPE::default();
                            if action.Type(&mut kind).is_err() || kind != TASK_ACTION_EXEC {
                                continue;
                            }
                            let Ok(exec) = action.cast::<IExecAction>() else {
                                continue;
                            };
                            let (mut file, mut args) = (BSTR::new(), BSTR::new());
                            let _ = exec.Path(&mut file);
                            let _ = exec.Arguments(&mut args);
                            let file = file.to_string();
                            let file = if file.contains(' ') && !file.starts_with('"') {
                                format!("\"{file}\"")
                            } else {
                                file
                            };
                            command = format!("{file} {args}").trim().to_owned();
                            break;
                        }
                    }
                    let name = task.Path().map(|p| p.to_string()).unwrap_or_default();
                    out.push(Entry {
                        place: Place::Task,
                        program: program(&expand(&command, var)),
                        command,
                        label: task.Name().ok().map(|n| n.to_string()),
                        on: task.Enabled().is_ok_and(|e| e.as_bool()),
                        name,
                        delayed: false,
                    });
                }
            }
            if let Ok(folders) = folder.GetFolders(0) {
                for i in 1..=folders.Count().unwrap_or(0) {
                    if let Ok(f) = folders.get_Item(&index(i)) {
                        walk(out, &f);
                    }
                }
            }
        }
    }

    /// The service manager, closed when dropped.
    struct Sc(SC_HANDLE);

    impl Drop for Sc {
        fn drop(&mut self) {
            // SAFETY: a handle this module opened, closed once.
            unsafe {
                let _ = CloseServiceHandle(self.0);
            }
        }
    }

    /// Each Windows program service: its name, its name to show, its
    /// process (0 when stopped).
    fn listed() -> Vec<(String, String, u32)> {
        // SAFETY: the manager closed when dropped; the buffer, 8-byte
        // aligned, as long as Windows asked for; the entries inside it.
        unsafe {
            let Ok(scm) =
                OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE)
            else {
                return Vec::new();
            };
            let scm = Sc(scm);
            let (mut needed, mut count) = (0u32, 0u32);
            let _ = EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                None,
                &mut needed,
                &mut count,
                None,
                PCWSTR::null(),
            );
            let mut store = vec![0u64; (needed as usize).div_ceil(8) + 1];
            let bytes =
                std::slice::from_raw_parts_mut(store.as_mut_ptr().cast::<u8>(), store.len() * 8);
            if EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(bytes),
                &mut needed,
                &mut count,
                None,
                PCWSTR::null(),
            )
            .is_err()
            {
                return Vec::new();
            }
            let items = std::slice::from_raw_parts(
                store.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            );
            items
                .iter()
                .map(|s| {
                    (
                        s.lpServiceName.to_string().unwrap_or_default(),
                        s.lpDisplayName.to_string().unwrap_or_default(),
                        s.ServiceStatusProcess.dwProcessId,
                    )
                })
                .collect()
        }
    }

    /// A service's start type, program and whether it starts late.
    fn config(scm: &Sc, name: &str) -> Option<(u32, String, bool)> {
        let wide = wide(name);
        // SAFETY: the service closed when dropped; buffers 8-byte aligned
        // and as long as Windows asked for.
        unsafe {
            let service =
                Sc(OpenServiceW(scm.0, PCWSTR(wide.as_ptr()), SERVICE_QUERY_CONFIG).ok()?);
            let mut needed = 0u32;
            let _ = QueryServiceConfigW(service.0, None, 0, &mut needed);
            let mut store = vec![0u64; (needed as usize).div_ceil(8) + 1];
            let config = store.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
            QueryServiceConfigW(
                service.0,
                Some(config),
                (store.len() * 8) as u32,
                &mut needed,
            )
            .ok()?;
            let start = (*config).dwStartType.0;
            let path = (*config).lpBinaryPathName.to_string().unwrap_or_default();
            let mut late = SERVICE_DELAYED_AUTO_START_INFO::default();
            let bytes = std::slice::from_raw_parts_mut(
                (&raw mut late).cast::<u8>(),
                std::mem::size_of::<SERVICE_DELAYED_AUTO_START_INFO>(),
            );
            let delayed = QueryServiceConfig2W(
                service.0,
                SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                Some(bytes),
                &mut needed,
            )
            .is_ok()
                && late.fDelayedAutostart.as_bool();
            Some((start, path, delayed))
        }
    }

    fn services(out: &mut Vec<Entry>, also: &[String]) {
        // SAFETY: the manager closed when dropped.
        let Ok(scm) = (unsafe {
            OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE)
        }) else {
            return;
        };
        let scm = Sc(scm);
        let windows = windows_dir();
        for (name, shown, _) in listed() {
            let Some((start, path, delayed)) = config(&scm, &name) else {
                continue;
            };
            let auto = start == SERVICE_AUTO_START.0;
            if !auto && !also.iter().any(|a| a.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let program = program(&expand(&path, var));
            if program.as_deref().is_none_or(|p| parts_own(p, &windows)) {
                continue;
            }
            out.push(Entry {
                place: Place::Service,
                name,
                command: path,
                program,
                label: Some(shown),
                on: auto,
                delayed,
            });
        }
    }

    /// Whether `name` is a service of a program, not Windows' own: one
    /// the Startup card may turn on or off.
    pub fn startup_service(name: &str) -> bool {
        // SAFETY: the manager closed when dropped.
        let Ok(scm) = (unsafe {
            OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE)
        }) else {
            return false;
        };
        let scm = Sc(scm);
        config(&scm, name)
            .and_then(|(_, path, _)| program(&expand(&path, var)))
            .is_some_and(|p| !parts_own(&p, &windows_dir()))
    }

    /// Whether a service's `program` is a part of Windows.
    fn parts_own(program: &Path, windows: &Path) -> bool {
        let beside: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramData"]
            .into_iter()
            .filter_map(var)
            .map(PathBuf::from)
            .collect();
        windows_own(program, windows) || defenders(program, &beside)
    }

    /// Each running service's process, by the service's name.
    pub fn service_pids() -> BTreeMap<String, u32> {
        listed()
            .into_iter()
            .filter(|(_, _, pid)| *pid != 0)
            .map(|(name, _, pid)| (name, pid))
            .collect()
    }

    /// When the person signed in to this session (FILETIME).
    pub fn logon() -> Option<u64> {
        let mut buf = PWSTR::null();
        let mut len = 0u32;
        // SAFETY: Windows' buffer read as its structure, then freed once.
        unsafe {
            WTSQuerySessionInformationW(
                None,
                WTS_CURRENT_SESSION,
                WTSSessionInfo,
                &mut buf,
                &mut len,
            )
            .ok()?;
            let at = if (len as usize) >= std::mem::size_of::<WTSINFOW>() {
                (*buf.0.cast::<WTSINFOW>()).LogonTime
            } else {
                0
            };
            WTSFreeMemory(buf.0.cast());
            u64::try_from(at).ok().filter(|t| *t > 0)
        }
    }

    /// Now (FILETIME).
    pub fn now() -> u64 {
        // SAFETY: no arguments.
        ticks(unsafe { GetSystemTimeAsFileTime() })
    }

    fn ticks(t: FILETIME) -> u64 {
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    }

    /// Every process this account may ask about: its parent, file, start
    /// and what it has used.
    pub fn processes() -> Vec<Proc> {
        let mut out = Vec::new();
        // SAFETY: the snapshot closed once; entries with their size set.
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return out;
            };
            let mut e = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(snap, &mut e).is_ok();
            while more {
                if let Some(p) = process(e.th32ProcessID, e.th32ParentProcessID) {
                    out.push(p);
                }
                more = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        out
    }

    fn process(pid: u32, parent: u32) -> Option<Proc> {
        if pid == 0 {
            return None;
        }
        // SAFETY: a handle closed below; out-parameters; the buffer and
        // its length.
        unsafe {
            let h: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let (mut created, mut exit, mut kernel, mut user) = Default::default();
            let times = GetProcessTimes(h, &mut created, &mut exit, &mut kernel, &mut user);
            let mut io = IO_COUNTERS::default();
            let io_ok = GetProcessIoCounters(h, &mut io).is_ok();
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let image = QueryFullProcessImageNameW(
                h,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .ok()
            .map(|()| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])));
            let _ = CloseHandle(h);
            times.ok()?;
            Some(Proc {
                pid,
                parent,
                image,
                created: ticks(created),
                used: Use {
                    cpu_ms: (ticks(kernel) + ticks(user)) / 10_000,
                    io: if io_ok {
                        io.ReadTransferCount + io.WriteTransferCount
                    } else {
                        0
                    },
                },
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KB: u64 = 1024;

    #[test]
    fn windows_says_on_with_an_even_first_byte() {
        assert!(approved_on(None));
        assert!(approved_on(Some(&[])));
        assert!(approved_on(Some(&[2, 0, 0, 0])));
        assert!(approved_on(Some(&[6, 0, 0, 0])));
        assert!(!approved_on(Some(&[3, 0, 0, 0])));
        assert!(!approved_on(Some(&[1, 0, 0, 0])));
        assert!(!approved_on(Some(&[7, 0, 0, 0])));
        let off = approved_value(false, 0x0102_0304_0506_0708);
        assert_eq!(off, [3, 0, 0, 0, 8, 7, 6, 5, 4, 3, 2, 1]);
        assert!(!approved_on(Some(&off)));
        assert_eq!(
            approved_value(true, 99),
            [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn a_command_names_its_program() {
        let p = |c: &str| program(c).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(
            p(r#""C:\Program Files\App\app.exe" --background"#).as_deref(),
            Some(r"C:\Program Files\App\app.exe")
        );
        assert_eq!(
            p(r"C:\Program Files\App\app.exe /min").as_deref(),
            Some(r"C:\Program Files\App\app.exe")
        );
        assert_eq!(
            p(r"C:\Tools\a.exe.backup\run.exe").as_deref(),
            Some(r"C:\Tools\a.exe.backup\run.exe")
        );
        assert_eq!(p("rundll32.exe x.dll,Run").as_deref(), Some("rundll32.exe"));
        assert_eq!(p(r"C:\x\start.cmd arg").as_deref(), Some(r"C:\x\start.cmd"));
        assert_eq!(p("   "), None);
    }

    #[test]
    fn names_in_percent_signs_are_put_in() {
        let var = |n: &str| (n == "ProgramFiles").then(|| r"C:\Program Files".to_owned());
        assert_eq!(
            expand(r"%ProgramFiles%\App\app.exe", var),
            r"C:\Program Files\App\app.exe"
        );
        assert_eq!(expand("100% %Unknown% %", var), "100% %Unknown% %");
    }

    #[test]
    fn windows_own_programs_are_told() {
        let w = Path::new(r"C:\Windows");
        assert!(windows_own(
            Path::new(r"C:\WINDOWS\System32\svchost.exe"),
            w
        ));
        assert!(windows_own(Path::new(r"\SystemRoot\System32\x.exe"), w));
        assert!(windows_own(Path::new(r"System32\drivers\x.sys"), w));
        assert!(!windows_own(Path::new(r"C:\Program Files\App\svc.exe"), w));
        assert!(!windows_own(Path::new(r"C:\WindowsApps\x.exe"), w));
    }

    /// The Startup card offered a switch for the antivirus.
    #[test]
    fn microsoft_defender_is_a_part_of_windows() {
        let beside = [r"C:\Program Files", r"C:\ProgramData"].map(PathBuf::from);
        let is = |p: &str| defenders(Path::new(p), &beside);
        assert!(is(
            r"C:\ProgramData\Microsoft\Windows Defender\Platform\4.18.1-0\MsMpEng.exe"
        ));
        assert!(is(r"c:\program files\Windows Defender\MsMpEng.exe"));
        assert!(is(
            r"C:\Program Files\Windows Defender Advanced Threat Protection\MsSense.exe"
        ));
        assert!(!is(r"C:\Program Files\App\Windows Defender\x.exe"));
        assert!(!is(r"C:\Program Files\Microsoft\EdgeUpdate\x.exe"));
        assert!(!is(r"D:\Windows Defender\x.exe"));
    }

    #[test]
    fn microsofts_bands() {
        let i = |cpu_ms, io| impact(Use { cpu_ms, io });
        assert_eq!(i(0, 0), Impact::Low);
        assert_eq!(i(299, 299 * KB), Impact::Low);
        assert_eq!(i(300, 0), Impact::Medium);
        assert_eq!(i(0, 300 * KB), Impact::Medium);
        assert_eq!(i(1000, 3 * KB * KB), Impact::Medium);
        assert_eq!(i(1001, 0), Impact::High);
        assert_eq!(i(0, 3 * KB * KB + 1), Impact::High);
    }

    fn entry(place: Place, name: &str, program: &str) -> Entry {
        Entry {
            place,
            name: name.to_owned(),
            command: program.to_owned(),
            program: Some(PathBuf::from(program)),
            label: None,
            on: true,
            delayed: false,
        }
    }

    fn proc(pid: u32, parent: u32, image: &str, created: u64, cpu_ms: u64, io: u64) -> Proc {
        Proc {
            pid,
            parent,
            image: Some(PathBuf::from(image)),
            created,
            used: Use { cpu_ms, io },
        }
    }

    #[test]
    fn a_program_and_what_it_started_are_counted_in_the_window() {
        let (from, until) = (1_000, 1_000 + WINDOW_SECS * TICKS);
        let entries = [
            entry(Place::UserRun, "Chat", r"C:\Chat\update.exe"),
            entry(Place::UserRun, "Gone", r"C:\Gone\gone.exe"),
            entry(Place::Service, "agent", r"C:\Agent\agent.exe"),
        ];
        let procs = [
            // The entry's program, and what it started.
            proc(10, 4, r"c:\chat\UPDATE.exe", from + 5, 200, 100 * KB),
            proc(11, 10, r"C:\Chat\chat.exe", from + 9, 900, 2_000 * KB),
            proc(12, 11, r"C:\Chat\helper.exe", from + 20, 100, 0),
            // Started before sign-in, or after the window: not counted.
            proc(13, 4, r"C:\Chat\update.exe", from - 1, 5_000, 0),
            proc(14, 11, r"C:\Chat\late.exe", until + 1, 5_000, 0),
            // A process whose parent number was used again before it.
            proc(15, 12, r"C:\Other\x.exe", from + 10, 5_000, 0),
            // The service's own process, from before sign-in.
            proc(20, 600, r"C:\Agent\agent.exe", 10, 50, KB),
        ];
        let pids = BTreeMap::from([("agent".to_owned(), 20)]);
        let used = attribute(&entries, &pids, &procs, from, until);
        assert_eq!(
            used.get("user-run:Chat"),
            Some(&Use {
                cpu_ms: 1_200,
                io: 2_100 * KB
            })
        );
        assert_eq!(used.get("user-run:Gone"), None, "not measured");
        assert_eq!(used.get("service:agent"), Some(&Use { cpu_ms: 50, io: KB }));
        assert_eq!(impact(used["user-run:Chat"]), Impact::High);
    }

    #[test]
    fn places_go_by_their_keys() {
        for p in [
            Place::UserRun,
            Place::MachineRun,
            Place::MachineRun32,
            Place::UserFolder,
            Place::CommonFolder,
            Place::Task,
            Place::Service,
        ] {
            assert_eq!(Place::from_key(p.key()), Some(p));
        }
        assert_eq!(Place::UserRun.approved(), Some((false, APPROVED_RUN)));
        assert_eq!(Place::MachineRun32.approved(), Some((true, APPROVED_RUN32)));
        assert_eq!(Place::Task.approved(), None);
    }
}
