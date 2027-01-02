//! The elevated task (`01` §4): the one way the app does what needs
//! administrator rights. The app itself never runs elevated.
//!
//! The app writes a typed request (`Request`: a fixed set of operations,
//! no "run this command") to a file and starts itself again through
//! Windows' administrator prompt as `vanta.exe --elevated-task <sha-256>
//! <path>`: one prompt for every operation in it. The hash is on the
//! command line, which is what the person agrees to; the elevated copy
//! hashes the bytes it read and parses those same bytes, so a file
//! changed in between is refused. The elevated copy writes no file (a
//! process with full rights writing into the user's folders could be led
//! elsewhere by a link) and answers only with its exit code; the app keeps
//! the record of what changed (the ledger, `01` §7) and reads every change
//! back itself.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use vanta_core::ledger::{self, Change, Edit, Ledger, System, Target, Value};
use vanta_core::tweaks::{catalog, Part, Tweak};

use crate::microphone::places;

/// The argument that starts the elevated task.
pub const ARG: &str = "--elevated-task";

/// The request format's version (2: the ledger's writes, `03` F4.1; 3:
/// the user it is for; 4: the microphone, `06` M1; 5: a volume mended).
const VERSION: u32 = 5;

/// The largest request (one is a few hundred bytes; putting every app's
/// icon back in folders of all users is some hundred thousand).
const LARGEST: u64 = 1024 * 1024;

/// What the elevated task may do: nothing else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Operation {
    /// `target` gets `value`: a place that needs rights and that VANTA
    /// changes (one a catalog tweak changes: a machine's or the default
    /// user's registry value, a service's start type, a command tweak; the
    /// shortcut arrow's picture and the icon of a shortcut of every user's,
    /// which 0.1.0 changed), with a value it can hold.
    Write { target: Target, value: Value },
    /// The fixed volume `volume` ("C") optimised as Windows' Optimize
    /// Drives does (`defrag C: /O`: TRIM on a solid-state drive, the
    /// Device health page's "Optimise now", `07` P7). Changes no setting.
    Optimise { volume: char },
    /// The file system of the fixed NTFS volume `volume` looked over while
    /// Windows runs, and mended (`chkdsk C: /scan`).
    Mend { volume: char },
    /// The machine's part of a Cleanup row (`07` P7): the places only an
    /// administrator may delete in, as `vanta_health::cleanup` lists them
    /// for this computer (no path comes with the request).
    Clean { what: Machine },
    /// PawnIO's own setup, which VANTA carries, run (General's optional
    /// component, `07` P8; [`crate::driver`]). Nothing comes with the
    /// request: the setup is the one of this build, by its SHA-256.
    InstallDriver,
    /// After this request's writes and Windows' audio started again: VANTA's
    /// effect is at work on this microphone, or every write is put back
    /// ([`crate::microphone`]).
    ProveMicrophone { guid: String },
}

/// The Cleanup rows with a part only an administrator may clean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Machine {
    WindowsTemp,
    UpdateCache,
    DeliveryOptimisation,
    CrashDumps,
    ShaderCaches,
    WindowsOld,
}

impl Machine {
    /// The row's part for `what`, when it has one.
    pub fn of(what: vanta_health::cleanup::What) -> Option<Machine> {
        use vanta_health::cleanup::What;
        Some(match what {
            What::WindowsTemp => Machine::WindowsTemp,
            What::UpdateCache => Machine::UpdateCache,
            What::DeliveryOptimisation => Machine::DeliveryOptimisation,
            What::CrashDumps => Machine::CrashDumps,
            What::ShaderCaches => Machine::ShaderCaches,
            What::WindowsOld => Machine::WindowsOld,
            _ => return None,
        })
    }

    fn what(self) -> vanta_health::cleanup::What {
        use vanta_health::cleanup::What;
        match self {
            Machine::WindowsTemp => What::WindowsTemp,
            Machine::UpdateCache => What::UpdateCache,
            Machine::DeliveryOptimisation => What::DeliveryOptimisation,
            Machine::CrashDumps => What::CrashDumps,
            Machine::ShaderCaches => What::ShaderCaches,
            Machine::WindowsOld => What::WindowsOld,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u32,
    pub operations: Vec<Operation>,
    /// The app's user (the SID's bytes in hexadecimal), for the user's own
    /// policies: written only when the prompt was answered by that same
    /// account (with another's, `HKCU` is that one's).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user: String,
}

/// How the elevated task ended: its exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Exit {
    /// Every operation made.
    Done = 0,
    /// Started without administrator rights.
    NotElevated = 10,
    /// Not `<sha-256> <path>`.
    Arguments = 11,
    /// The file could not be read, or is too large.
    Unreadable = 12,
    /// The file's SHA-256 is not the one given.
    Hash = 13,
    /// Not a request of this version, or an operation outside the set.
    NotARequest = 14,
    /// An operation failed (the app reads every change back and puts
    /// back what it asked for).
    Failed = 15,
    /// The user's own policies asked for, and the prompt answered with
    /// another account.
    OtherUser = 16,
    /// The microphone gave sound that did not go through VANTA's effect;
    /// everything is as it was. So with the three below.
    MicrophoneAsBefore = 17,
    /// Windows does not have that microphone now.
    MicrophoneGone = 18,
    /// Windows lets no desktop program use the microphone.
    MicrophoneRefused = 19,
    /// Another program has the microphone for itself.
    MicrophoneTaken = 20,
    /// Every operation made, and a volume had a fault that was mended.
    Mended = 21,
    /// As [`Exit::Mended`], but Windows mends it only at its next start.
    MendedAtTheNextStart = 22,
}

impl Exit {
    pub fn from_code(code: u32) -> Option<Exit> {
        [
            Exit::Done,
            Exit::NotElevated,
            Exit::Arguments,
            Exit::Unreadable,
            Exit::Hash,
            Exit::NotARequest,
            Exit::Failed,
            Exit::OtherUser,
            Exit::MicrophoneAsBefore,
            Exit::MicrophoneGone,
            Exit::MicrophoneRefused,
            Exit::MicrophoneTaken,
            Exit::Mended,
            Exit::MendedAtTheNextStart,
        ]
        .into_iter()
        .find(|e| *e as u32 == code)
    }
}

/// The SHA-256 of `bytes` (CNG).
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut out = [0u8; 32];
    // SAFETY: the pseudo-handle needs no opening (Windows 10 and later);
    // both slices are valid for the call.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut out) };
    assert!(status.is_ok(), "BCryptHash: {status:?}");
    out
}

/// The SID of the account this process runs as, its bytes.
#[cfg(windows)]
pub fn user_sid() -> Option<Vec<u8>> {
    sid_of(std::process::id())
}

/// The SID of the account the process `id` runs as, its bytes.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn sid_of(id: u32) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetLengthSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: the process and the token are closed once; the buffer is as
    // long as Windows asked for and aligned for TOKEN_USER; the SID lies
    // inside it.
    unsafe {
        let mut token = HANDLE::default();
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        opened.ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let read = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            len,
            &mut len,
        );
        let _ = CloseHandle(token);
        read.ok()?;
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let sid = user.User.Sid;
        let n = GetLengthSid(sid) as usize;
        Some(std::slice::from_raw_parts(sid.0.cast::<u8>(), n).to_vec())
    }
}

/// Lowercase hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The request in `bytes`, when their SHA-256 is `id` and every operation
/// is in the set: a place VANTA changes with rights, and a value that
/// place can hold.
pub fn check(bytes: &[u8], id: &str) -> Result<Request, Exit> {
    if hex(&sha256(bytes)) != id {
        return Err(Exit::Hash);
    }
    let request: Request = serde_json::from_slice(bytes).map_err(|_| Exit::NotARequest)?;
    if request.version != VERSION || request.operations.is_empty() {
        return Err(Exit::NotARequest);
    }
    if !request.operations.iter().all(allowed) {
        return Err(Exit::NotARequest);
    }
    Ok(request)
}

/// Whether `operation` is in the set, with a value its place can hold.
fn allowed(operation: &Operation) -> bool {
    match operation {
        Operation::Write { target, value } if places::is_place(target) => {
            places::may_hold(&ledger::windows::Windows, target, value, &beside())
        }
        Operation::Write { target, value } => in_the_set(target) && holds(target, value),
        Operation::ProveMicrophone { guid } => places::is_microphone(guid),
        Operation::Optimise { volume } | Operation::Mend { volume } => volume.is_ascii_uppercase(),
        Operation::Clean { .. } | Operation::InstallDriver => true,
    }
}

/// The folder of this program: the microphone effect's library is in it.
fn beside() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

/// Whether `target` is a place VANTA changes with rights: one a catalog
/// tweak changes, the shortcut arrow's picture, or the icon of a shortcut
/// of every user's (0.1.0's looks and app icons, put back from the
/// ledger: `03` F4.4).
fn in_the_set(target: &Target) -> bool {
    if let Target::ShortcutIcon { path } = target {
        return ledger::shared(path);
    }
    if startup_place(target) {
        return true;
    }
    *target == trim()
        || *target == ledger::migrate::shortcut_arrows()
        || catalog::all().iter().any(|t| {
            t.ops
                .iter()
                .any(|op| Part::of(op) == Part::Machine && ledger::tweak_target(t, op) == *target)
        })
}

/// Whether `target` is a place Device health's Startup card changes
/// (`07` P7): Windows' own on or off for the machine's Run keys and every
/// user's Startup folder, a scheduled task that is not Windows' own, a
/// service of a program (not of Windows).
fn startup_place(target: &Target) -> bool {
    use vanta_health::startup::{APPROVED_FOLDER, APPROVED_RUN, APPROVED_RUN32};
    match target {
        Target::Registry {
            hive: ledger::Hive::Machine,
            key,
            ..
        } => [APPROVED_RUN, APPROVED_RUN32, APPROVED_FOLDER]
            .iter()
            .any(|k| key.eq_ignore_ascii_case(k)),
        Target::Task { path } => {
            let lower = path.to_ascii_lowercase();
            lower.starts_with('\\') && !lower.starts_with(r"\microsoft\") && !lower.contains("..")
        }
        Target::Service { name } => vanta_health::startup::startup_service(name),
        _ => false,
    }
}

/// Whether `value` is one `target` can hold: a registry value of a known
/// type, a start type, on or off; for Windows' own startup on or off, the
/// value Task Manager writes.
fn holds(target: &Target, value: &Value) -> bool {
    if let (
        Target::Registry {
            hive: ledger::Hive::Machine,
            ..
        },
        Value::Registry { kind, bytes },
    ) = (target, value)
    {
        if startup_place(target) {
            return *kind == Value::REG_BINARY && bytes.len() == 12 && matches!(bytes[0], 2 | 3);
        }
    }
    match (target, value) {
        (Target::Registry { .. }, Value::Missing) => true,
        (Target::Registry { .. }, Value::Registry { kind, .. }) => {
            matches!(kind, 1 | 2 | 3 | 4 | 7 | 11)
        }
        (Target::Service { .. }, Value::Start { code, delayed }) => {
            *code <= 4 && (*code == 2 || !delayed)
        }
        (Target::TweakCommand { .. }, Value::Flag { .. }) => true,
        (Target::PowerPlan, Value::Plan { guid }) => vanta_core::tweaks::is_guid(guid),
        (Target::ShortcutIcon { .. }, Value::Missing | Value::Icon { .. }) => true,
        (Target::Task { .. }, Value::Flag { .. }) => true,
        _ => false,
    }
}

/// The elevated task: `args` are what follows [`ARG`]. Returns the exit
/// code.
pub fn serve(args: &[String]) -> u32 {
    serve_as(args, crate::elevation::is_elevated()) as u32
}

fn serve_as(args: &[String], elevated: bool) -> Exit {
    if !elevated {
        return Exit::NotElevated;
    }
    let [id, path] = args else {
        return Exit::Arguments;
    };
    if id.len() != 64 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Exit::Arguments;
    }
    let Some(bytes) = read_small(Path::new(path)) else {
        return Exit::Unreadable;
    };
    let request = match check(&bytes, id) {
        Ok(r) => r,
        Err(e) => return e,
    };
    perform(request.operations, &request.user)
}

/// Does `operations`, each checked again, for the user `user` (as in a
/// [`Request`]). The elevated task's work, and the uninstaller's part with
/// rights, which puts Windows back with it.
pub fn perform(operations: Vec<Operation>, user: &str) -> Exit {
    if !operations.iter().all(allowed) {
        return Exit::NotARequest;
    }
    let users = operations.iter().any(|o| {
        matches!(
            o,
            Operation::Write {
                target: Target::Registry {
                    hive: ledger::Hive::User,
                    ..
                },
                ..
            }
        )
    });
    if users && user_sid().map(|s| hex(&s)).as_deref() != Some(user) {
        return Exit::OtherUser;
    }
    let (mut changes, mut optimised, mut microphone) = (Vec::new(), true, None);
    let mut found = Scan::Clean;
    let mut work = Vec::new();
    for operation in operations {
        match operation {
            Operation::Write { target, value } => changes.push(Change { target, value }),
            Operation::ProveMicrophone { guid } => microphone = Some(guid),
            other => work.push(other),
        }
    }
    if changes.iter().any(|c| places::is_place(&c.target)) {
        let made = crate::microphone::write(&changes, microphone.as_deref());
        if made != Exit::Done {
            return made;
        }
    } else if !changes.is_empty() {
        let mut windows = ledger::windows::Windows;
        optimised &= windows.write(&changes).iter().all(Option::is_none);
    }
    // After the writes: a drive is optimised with TRIM on already.
    for operation in work {
        match operation {
            Operation::Optimise { volume } => optimised &= optimise(volume),
            Operation::Mend { volume } => found = found.max(mend(volume)),
            Operation::Clean { what } => optimised &= clean(what),
            Operation::InstallDriver => optimised &= crate::driver::install(),
            Operation::Write { .. } | Operation::ProveMicrophone { .. } => {}
        }
    }
    match found {
        _ if !optimised => Exit::Failed,
        Scan::Clean => Exit::Done,
        Scan::Mended => Exit::Mended,
        Scan::AtTheNextStart => Exit::MendedAtTheNextStart,
        Scan::Failed => Exit::Failed,
    }
}

/// What looking a volume over came to, the worst last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Scan {
    Clean,
    Mended,
    AtTheNextStart,
    Failed,
}

/// What `chkdsk /scan` came to: `code` is what it ended with (none: it did
/// not run), 0 when it found nothing; `state` is what Windows says of the
/// volume after it.
fn scanned(code: Option<i32>, state: Option<vanta_core::volume_health::State>) -> Scan {
    use vanta_core::volume_health::State;
    match (code, state) {
        (Some(_), Some(State::AtTheNextStart)) => Scan::AtTheNextStart,
        (Some(0), _) => Scan::Clean,
        (Some(1), _) | (Some(2), Some(State::Healthy)) => Scan::Mended,
        _ => Scan::Failed,
    }
}

/// How Windows' own check looks a volume over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    /// The whole of it, with the volume to itself.
    Whole,
    /// While programs use it.
    InUse,
}

/// A volume looked over and mended: whole when nothing uses it, else while
/// it is in use. `windows_own`: Windows runs from it. `look` runs one check
/// and gives what it ended with, `state` what Windows says of the volume.
fn look_over(
    windows_own: bool,
    look: &mut dyn FnMut(Look) -> Option<i32>,
    state: &mut dyn FnMut() -> Option<vanta_core::volume_health::State>,
) -> Scan {
    if !windows_own {
        match look(Look::Whole) {
            Some(0) => return Scan::Clean,
            Some(1 | 2) => return Scan::Mended,
            // In use.
            _ => {}
        }
    }
    let code = look(Look::InUse);
    match scanned(code, state()) {
        // It ends with 5 too when it mended all it found: a second look
        // tells.
        Scan::Failed if code.is_some() => match scanned(look(Look::InUse), state()) {
            Scan::Clean if code != Some(3) => Scan::Mended,
            second => second,
        },
        found => found,
    }
}

/// The file system of the fixed volume `volume` looked over and mended by
/// Windows' own check, while Windows runs.
fn mend(volume: char) -> Scan {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use vanta_health::drives;
        if !drives::fixed_letters().contains(&volume) || !drives::is_ntfs(volume) {
            return Scan::Failed;
        }
        // No console window of its own.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut look = |how| {
            let (exe, args) = match how {
                Look::Whole => drives::whole_check_command(volume)?,
                Look::InUse => drives::scan_command(volume)?,
            };
            // With nothing to read, a volume in use is left alone and
            // nothing is planned for Windows' next start.
            std::process::Command::new(exe)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .ok()?
                .code()
        };
        let mut state = || vanta_core::volume_health::state(volume);
        look_over(drives::is_windows_own(volume), &mut look, &mut state)
    }
    #[cfg(not(windows))]
    {
        let _ = volume;
        Scan::Failed
    }
}

/// The machine's part of a Cleanup row cleaned: its places as this
/// computer names them, with the rights to delete what Windows' installer
/// owns. Files in use stay, which is no failure.
fn clean(what: Machine) -> bool {
    #[cfg(windows)]
    {
        use vanta_health::cleanup;
        if what == Machine::DeliveryOptimisation {
            return cleanup::clean_delivery_optimisation();
        }
        if what == Machine::UpdateCache && vanta_health::integrity::downloads_wait() {
            return true;
        }
        let Some(places) = cleanup::Places::here(Vec::new()) else {
            return false;
        };
        cleanup::take_rights();
        cleanup::clean_all(what.what(), &places, 0, true, std::time::SystemTime::now());
        true
    }
    #[cfg(not(windows))]
    {
        let _ = what;
        false
    }
}

/// Runs Windows' own optimiser on `volume`, a fixed volume; whether it
/// ended well.
fn optimise(volume: char) -> bool {
    #[cfg(windows)]
    {
        let fixed = vanta_health::drives::fixed_letters().contains(&volume);
        let Some((exe, args)) = vanta_health::drives::optimise_command(volume) else {
            return false;
        };
        use std::os::windows::process::CommandExt;
        // No console window of its own.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        fixed
            && std::process::Command::new(exe)
                .args(args)
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .is_ok_and(|s| s.success())
    }
    #[cfg(not(windows))]
    {
        let _ = volume;
        false
    }
}

fn read_small(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(LARGEST + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LARGEST).then_some(bytes)
}

/// How asking for the elevated task went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// It ran and ended with this.
    Ended(Exit),
    /// It ended with a code of no [`Exit`] (it crashed).
    Crashed(u32),
    /// The person said no to the prompt.
    Declined,
    /// It could not be started (or the request not written).
    Unstarted(String),
}

/// The folder for requests in the app's data folder `dir`.
fn requests(dir: &Path) -> PathBuf {
    dir.join("elevated")
}

/// Runs `operations` in the elevated task: one prompt; waits for it to end.
/// Blocks: call it off the UI thread.
pub fn ask(dir: &Path, operations: Vec<Operation>) -> Asked {
    match std::env::current_exe() {
        Ok(exe) => ask_with(&exe, dir, operations),
        Err(e) => Asked::Unstarted(e.to_string()),
    }
}

/// [`ask`] with `exe` as the elevated task's program (tests: the built
/// `vanta.exe`).
pub fn ask_with(exe: &Path, dir: &Path, operations: Vec<Operation>) -> Asked {
    let bytes = match serde_json::to_vec(&Request {
        version: VERSION,
        operations,
        user: user_sid().map(|s| hex(&s)).unwrap_or_default(),
    }) {
        Ok(b) => b,
        Err(e) => return Asked::Unstarted(e.to_string()),
    };
    // Not the prompt first, and then a refusal.
    if bytes.len() as u64 > LARGEST {
        return Asked::Unstarted("too much is asked for at once".into());
    }
    let id = hex(&sha256(&bytes));
    let folder = requests(dir);
    let path = folder.join(format!("{id}.json"));
    if let Err(e) = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, &bytes)) {
        return Asked::Unstarted(e.to_string());
    }
    let asked = run_elevated(exe, &[ARG, &id, &path.to_string_lossy()]);
    let _ = std::fs::remove_file(&path);
    asked
}

/// Starts this program with `args` through the administrator prompt and
/// waits for it.
#[cfg(windows)]
#[allow(unsafe_code)]
fn run_elevated(exe: &Path, args: &[&str]) -> Asked {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    let exe = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(command_line(args));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: 0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call.
    if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
        return if e.code() == ERROR_CANCELLED.to_hresult() {
            Asked::Declined
        } else {
            Asked::Unstarted(e.to_string())
        };
    }
    if info.hProcess.is_invalid() {
        return Asked::Unstarted("no process".into());
    }
    let mut code = 0u32;
    // SAFETY: the process handle ShellExecuteExW returned, closed once.
    let read = unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        let r = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        r
    };
    match read {
        Ok(()) => Exit::from_code(code).map_or(Asked::Crashed(code), Asked::Ended),
        Err(e) => Asked::Unstarted(e.to_string()),
    }
}

/// `args` as one command line, each quoted when it holds a space.
fn command_line(args: &[&str]) -> String {
    args.iter()
        .map(|a| {
            if a.contains(' ') || a.is_empty() {
                format!("\"{a}\"")
            } else {
                (*a).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Why a change that needs rights was not made: the prompt was declined.
pub const DECLINED: &str = "declined";

/// Why the user's own policies were not changed: the prompt was answered
/// with another account ([`Exit::OtherUser`]).
pub const OTHER_USER: &str = "approved with another account: your own policies stay as they are";

/// Why the microphone's effect was not turned on: see [`Exit`].
pub const AS_BEFORE: &str = "the microphone's sound did not go through VANTA";
pub const GONE: &str = "Windows does not have this microphone now";
pub const REFUSED: &str = "Windows lets no desktop app use the microphone";
pub const TAKEN: &str = "another app has the microphone for itself";

/// Windows as the app changes it: the user's own places here, every place
/// that needs rights in one elevated task (one prompt a step).
pub struct AppSystem<'a> {
    /// Has operations done with rights.
    ask: Box<dyn FnMut(Vec<Operation>) -> Asked + 'a>,
    /// The microphone whose effect must be at work after the first step.
    proving: Option<String>,
}

impl<'a> AppSystem<'a> {
    /// `exe` runs the elevated task (the app itself; tests: the built
    /// `vanta.exe`); `dir` is the app's data folder.
    pub fn new(exe: &'a Path, dir: &'a Path) -> AppSystem<'a> {
        Self::through(Box::new(move |operations| ask_with(exe, dir, operations)))
    }

    /// `ask` has done what needs rights (the uninstaller: its part that has
    /// them already).
    pub fn through(ask: Box<dyn FnMut(Vec<Operation>) -> Asked + 'a>) -> AppSystem<'a> {
        AppSystem { ask, proving: None }
    }

    /// The next step's writes stay only when VANTA's effect is then at work
    /// on the microphone `guid`.
    pub fn proving(self, guid: &str) -> AppSystem<'a> {
        AppSystem {
            proving: Some(guid.to_owned()),
            ..self
        }
    }
}

impl System for AppSystem<'_> {
    fn read(&self, target: &Target) -> Result<Value, String> {
        ledger::windows::Windows.read(target)
    }

    fn gone(&self, change: &Change) -> bool {
        ledger::windows::Windows.gone(change)
    }

    fn write(&mut self, changes: &[Change]) -> Vec<Option<String>> {
        let (theirs, mine): (Vec<usize>, Vec<usize>) =
            (0..changes.len()).partition(|&i| changes[i].target.needs_rights());
        let mut out = vec![None; changes.len()];
        for i in mine {
            out[i] = ledger::windows::Windows
                .write(std::slice::from_ref(&changes[i]))
                .remove(0);
        }
        if theirs.is_empty() {
            return out;
        }
        let writes = theirs.iter().map(|&i| Operation::Write {
            target: changes[i].target.clone(),
            value: changes[i].value.clone(),
        });
        let proof = self.proving.take();
        let operations = writes
            .chain(proof.map(|guid| Operation::ProveMicrophone { guid }))
            .collect();
        let why = match (self.ask)(operations) {
            Asked::Ended(Exit::Done) => None,
            Asked::Declined => Some(DECLINED.to_owned()),
            Asked::Ended(Exit::OtherUser) => Some(OTHER_USER.to_owned()),
            Asked::Ended(Exit::MicrophoneAsBefore) => Some(AS_BEFORE.to_owned()),
            Asked::Ended(Exit::MicrophoneGone) => Some(GONE.to_owned()),
            Asked::Ended(Exit::MicrophoneRefused) => Some(REFUSED.to_owned()),
            Asked::Ended(Exit::MicrophoneTaken) => Some(TAKEN.to_owned()),
            Asked::Unstarted(e) => Some(e),
            Asked::Ended(e) => Some(format!("{e:?}")),
            Asked::Crashed(c) => Some(format!("ended with {c:#x}")),
        };
        for i in theirs {
            out[i].clone_from(&why);
        }
        out
    }
}

/// NTFS's TRIM, for every solid-state drive: on when 0 or missing.
pub fn trim() -> Target {
    Target::Registry {
        hive: ledger::Hive::Machine,
        key: r"SYSTEM\CurrentControlSet\Control\FileSystem".to_owned(),
        name: "DisableDeleteNotification".to_owned(),
    }
}

/// The ledger's source for TRIM turned on.
pub const TRIM: &str = "trim";

/// Takes care of a drive, in one prompt: TRIM turned on when `trim_off`
/// (through the ledger), the file systems of its volumes `ntfs` looked
/// over and mended, and every volume in `volumes` optimised. Blocks: call
/// it off the UI thread.
pub fn care(dir: &Path, trim_off: bool, ntfs: &[char], volumes: &[char]) -> Asked {
    match std::env::current_exe() {
        Ok(exe) => care_in(dir, trim_off, ntfs, volumes, &mut |operations| {
            ask_with(&exe, dir, operations)
        }),
        Err(e) => Asked::Unstarted(e.to_string()),
    }
}

/// [`care`], what needs rights done by `ask`.
fn care_in(
    dir: &Path,
    trim_off: bool,
    ntfs: &[char],
    volumes: &[char],
    ask: &mut dyn FnMut(Vec<Operation>) -> Asked,
) -> Asked {
    let mend = ntfs.iter().map(|&volume| Operation::Mend { volume });
    let optimise = volumes.iter().map(|&volume| Operation::Optimise { volume });
    let work: Vec<Operation> = mend.chain(optimise).collect();
    if !trim_off {
        return ask(work);
    }
    let mut ended = None;
    let made = {
        let mut sys = AppSystem::through(Box::new(|writes: Vec<Operation>| {
            // Its own steps back, should the write not hold, are writes alone.
            if ended.is_some() {
                return ask(writes);
            }
            let asked = ask(writes.into_iter().chain(work.iter().cloned()).collect());
            ended = Some(asked.clone());
            match asked {
                // The write was made; what the look over found is told apart.
                Asked::Ended(Exit::Mended | Exit::MendedAtTheNextStart) => Asked::Ended(Exit::Done),
                other => other,
            }
        }));
        let _ledger = ledger::lock();
        let on = Change {
            target: trim(),
            value: Value::dword(0),
        };
        Ledger::open(dir, &sys).and_then(|mut ledger| {
            switch_in(&mut ledger, &mut sys, TRIM, on, |held| {
                *held == Value::Missing || *held == Value::dword(0)
            })
        })
    };
    match (ended, made) {
        (Some(asked), Ok(())) => asked,
        // The prompt declined, or a part of it that failed.
        (Some(asked), Err(_)) if !matches!(asked, Asked::Ended(Exit::Done)) => asked,
        (_, Err(why)) => Asked::Unstarted(why),
        (None, Ok(())) => ask(work),
    }
}

/// Turns tweaks on or off (`(id, on)` pairs) through the ledger (`01`
/// §7), in one step: one prompt for every place that needs rights. On
/// makes the tweak's values, or takes back what VANTA changed when it was
/// on before; off takes back what VANTA changed for it, or makes its own
/// "off" when VANTA changed nothing. A tweak that does not
/// read back as asked is put back as it was. Returns what failed, as
/// "id: why". Blocks: call it off the UI thread.
pub fn set_tweaks(dir: &Path, changes: &[(String, bool)]) -> Vec<String> {
    match std::env::current_exe() {
        Ok(exe) => set_tweaks_with(&exe, dir, changes),
        Err(e) => vec![e.to_string()],
    }
}

/// [`set_tweaks`] with `exe` as the elevated task's program (tests: the
/// built `vanta.exe`).
pub fn set_tweaks_with(exe: &Path, dir: &Path, changes: &[(String, bool)]) -> Vec<String> {
    let mut sys = AppSystem::new(exe, dir);
    let mut ledger = match Ledger::open(dir, &sys) {
        Ok(l) => l,
        Err(e) => return vec![e],
    };
    let mut failed = Vec::new();
    let mut edits = Vec::new();
    for (id, on) in changes {
        let Some(t) = catalog::find(id) else {
            failed.push(format!("{id}: unknown"));
            continue;
        };
        edits.push(tweak_edit(&ledger, &t, *on));
    }
    for f in ledger.edit(&mut sys, &edits) {
        let id = f.source.strip_prefix("tweak:").unwrap_or(&f.source);
        failed.push(format!("{id}: {}", f.why));
    }
    failed
}

/// What turns `t` on or off in `ledger` (see [`set_tweaks`]).
fn tweak_edit(ledger: &Ledger, t: &Tweak, on: bool) -> Edit {
    let source = ledger::tweak_source(t.id);
    let changes = ledger::tweak_changes(t, on);
    // What each place VANTA changed held before is what on makes of it, or
    // nothing where Windows has the tweak on by itself (Game Mode).
    let was_on = || {
        changes.iter().all(|c| {
            ledger
                .entries()
                .iter()
                .find(|e| e.source == source && e.target == c.target)
                .is_none_or(|e| {
                    e.before.is(&c.value) || e.before == Value::Missing && (t.by_itself)()
                })
        })
    };
    if ledger.has(&source) && (!on || was_on()) {
        Edit::Undo { source }
    } else {
        Edit::Apply { source, changes }
    }
}

/// A switch through the ledger (`01` §7): takes back what VANTA changed
/// under `source` when that gives what is asked for (`gives`, of what the
/// place held before), else makes `change` under it; one prompt when the
/// place needs rights (Device health's Startup, `07` P7). Blocks: call it
/// off the UI thread.
pub fn switch(
    dir: &Path,
    source: &str,
    change: Change,
    gives: impl Fn(&Value) -> bool,
) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    switch_with(&exe, dir, source, change, gives)
}

/// [`switch`] with `exe` as the elevated task's program.
pub fn switch_with(
    exe: &Path,
    dir: &Path,
    source: &str,
    change: Change,
    gives: impl Fn(&Value) -> bool,
) -> Result<(), String> {
    let mut sys = AppSystem::new(exe, dir);
    let mut ledger = Ledger::open(dir, &sys)?;
    switch_in(&mut ledger, &mut sys, source, change, gives)
}

/// [`switch`] in `ledger`, through `sys`.
fn switch_in(
    ledger: &mut Ledger,
    sys: &mut dyn System,
    source: &str,
    change: Change,
    gives: impl Fn(&Value) -> bool,
) -> Result<(), String> {
    // Switched outside VANTA since: what was there first may be the
    // opposite of what is asked for now.
    let back = ledger
        .entries()
        .iter()
        .find(|e| e.source == source && e.target == change.target)
        .is_some_and(|e| gives(&e.before));
    let edit = if back {
        Edit::Undo {
            source: source.to_owned(),
        }
    } else {
        Edit::Apply {
            source: source.to_owned(),
            changes: vec![change],
        }
    };
    match ledger.edit(sys, &[edit]).into_iter().next() {
        Some(f) => Err(f.why),
        None => Ok(()),
    }
}

/// Takes back what `source` changed, through the ledger (`01` §7): one
/// prompt for every place that needs rights. Blocks: call it off the UI
/// thread.
pub fn undo(dir: &Path, source: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    undo_with(&exe, dir, source)
}

/// [`undo`] with `exe` as the elevated task's program.
pub fn undo_with(exe: &Path, dir: &Path, source: &str) -> Result<(), String> {
    let mut sys = AppSystem::new(exe, dir);
    let mut ledger = Ledger::open(dir, &sys)?;
    ledger.undo(&mut sys, source).map_err(|f| f.why)
}

/// Takes back everything VANTA changed ("Reset everything", `01` §7):
/// every place the ledger holds gets what it had before VANTA, with one
/// prompt for those that need rights. Returns what failed, as "source:
/// why". Blocks: call it off the UI thread.
pub fn reset(dir: &Path) -> Vec<String> {
    match std::env::current_exe() {
        Ok(exe) => reset_with(&exe, dir),
        Err(e) => vec![e.to_string()],
    }
}

/// [`reset`] with `exe` as the elevated task's program.
pub fn reset_with(exe: &Path, dir: &Path) -> Vec<String> {
    let mut sys = AppSystem::new(exe, dir);
    let mut ledger = match Ledger::open(dir, &sys) {
        Ok(l) => l,
        Err(e) => return vec![e],
    };
    ledger
        .undo_all(&mut sys)
        .into_iter()
        .map(|f| format!("{}: {}", f.source, f.why))
        .collect()
}

/// Given to the copy that [`restart_unelevated`] starts: whatever rights it
/// got, it is not started once more.
pub const WENT_DOWN: &str = "--went-down";

/// Whether the copy started with `args` is to be started again without the
/// rights: not when it was already, nor when there is nothing to go down to
/// ([`crate::elevation::can_go_down`]).
pub fn goes_down(args: &[String], can: bool) -> bool {
    can && !args.iter().any(|a| a == WENT_DOWN)
}

/// Started elevated (not as the task): starts this program again with the
/// desktop's own rights, through Explorer, with the same arguments. Not
/// done when `VANTA_DATA_DIR` is set: the new copy would not have it.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn restart_unelevated(args: &[String]) -> windows::core::Result<()> {
    use windows::core::{Interface, BSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, IDispatch, IServiceProvider, CLSCTX_LOCAL_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{
        IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SID_STopLevelBrowser,
        ShellWindows, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH,
    };
    if std::env::var_os("VANTA_DATA_DIR").is_some() {
        return Err(windows::core::Error::new(
            windows::Win32::Foundation::E_ABORT,
            "VANTA_DATA_DIR would not follow",
        ));
    }
    let exe = std::env::current_exe().map_err(|e| {
        windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string())
    })?;
    let args = args.iter().map(String::as_str);
    let line: Vec<&str> = args.chain([WENT_DOWN]).collect();
    // SAFETY: COM on this thread, every interface released on drop.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let nothing = VARIANT::default();
        let mut hwnd = 0i32;
        let desktop = windows.FindWindowSW(
            &nothing,
            &nothing,
            SWC_DESKTOP,
            &mut hwnd,
            SWFO_NEEDDISPATCH,
        )?;
        let provider: IServiceProvider = desktop.cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        let background: IDispatch = view.GetItemObject(SVGIO_BACKGROUND)?;
        let folder: IShellFolderViewDual = background.cast()?;
        let shell: IShellDispatch2 = folder.Application()?.cast()?;
        shell.ShellExecute(
            &BSTR::from(exe.to_string_lossy().as_ref()),
            &VARIANT::from(command_line(&line).as_str()),
            &nothing,
            &nothing,
            &nothing,
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_looking_a_volume_over_came_to_is_told_apart() {
        use super::{scanned, Scan};
        use vanta_core::volume_health::State;
        assert_eq!(scanned(Some(0), Some(State::Healthy)), Scan::Clean);
        assert_eq!(scanned(Some(0), None), Scan::Clean);
        assert_eq!(scanned(Some(1), Some(State::Healthy)), Scan::Mended);
        // What only the next start can mend is never called mended.
        for code in [0, 1, 2, 3, 11] {
            let waits = scanned(Some(code), Some(State::AtTheNextStart));
            assert_eq!(waits, Scan::AtTheNextStart);
        }
        assert_eq!(scanned(Some(3), Some(State::Healthy)), Scan::Failed);
        assert_eq!(scanned(None, Some(State::Healthy)), Scan::Failed);
        assert_eq!(scanned(None, Some(State::AtTheNextStart)), Scan::Failed);
        assert!(Scan::Clean < Scan::Mended && Scan::AtTheNextStart < Scan::Failed);
    }

    /// Tried on broken volumes in the lab machine: a wrong map of the free
    /// places is seen by the whole check only, and the look at a volume in
    /// use ends with 5 when it mended everything, which was told as a
    /// failure.
    #[test]
    fn a_volume_is_checked_whole_when_nothing_uses_it() {
        use super::{look_over, Look, Scan};
        use vanta_core::volume_health::State;
        let run = |own: bool, codes: &[Option<i32>], state: State| {
            let (mut looks, mut left) = (Vec::new(), codes.iter());
            let mut look = |how| {
                looks.push(how);
                *left.next().expect("one look too many")
            };
            let came = look_over(own, &mut look, &mut || Some(state));
            assert!(left.next().is_none(), "a look was left out");
            (came, looks)
        };
        use Look::{InUse, Whole};
        let healthy = State::Healthy;
        assert_eq!(run(false, &[Some(0)], healthy), (Scan::Clean, vec![Whole]));
        assert_eq!(run(false, &[Some(1)], healthy), (Scan::Mended, vec![Whole]));
        // In use: looked at as it is.
        let used = run(false, &[Some(3), Some(0)], healthy);
        assert_eq!(used, (Scan::Clean, vec![Whole, InUse]));
        // Windows' own is never asked for whole.
        assert_eq!(run(true, &[Some(0)], healthy), (Scan::Clean, vec![InUse]));
        // All mended while in use: the second look finds nothing.
        let mended = run(true, &[Some(5), Some(0)], healthy);
        assert_eq!(mended, (Scan::Mended, vec![InUse, InUse]));
        // It could not look the first time: nothing is said to be mended.
        assert_eq!(run(true, &[Some(3), Some(0)], healthy).0, Scan::Clean);
        assert_eq!(run(true, &[Some(5), Some(5)], healthy).0, Scan::Failed);
        assert_eq!(run(true, &[Some(3), Some(3)], healthy).0, Scan::Failed);
        assert_eq!(run(true, &[None], healthy).0, Scan::Failed);
        let waits = run(true, &[Some(5)], State::AtTheNextStart);
        assert_eq!(waits.0, Scan::AtTheNextStart);
    }

    use super::*;

    /// One prompt for all of it; TRIM's own switch only where it is off.
    #[test]
    fn a_drive_is_cared_for_in_one_prompt() {
        let dir = std::env::temp_dir().join(format!("vanta-care-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let work = [
            Operation::Mend { volume: 'C' },
            Operation::Optimise { volume: 'C' },
            Operation::Optimise { volume: 'D' },
        ];
        let mut asked: Vec<Vec<Operation>> = Vec::new();
        let mut say = |said: Asked, trim_off: bool| {
            asked.clear();
            let came = care_in(&dir, trim_off, &['C'], &['C', 'D'], &mut |operations| {
                asked.push(operations);
                said.clone()
            });
            (came, asked.clone())
        };
        let (came, asks) = say(Asked::Ended(Exit::Mended), false);
        assert!(matches!(came, Asked::Ended(Exit::Mended)));
        assert_eq!(asks, [work.to_vec()], "TRIM is on: nothing of it is asked");

        // Declined: said so, and nothing is kept as VANTA's.
        let (came, asks) = say(Asked::Declined, true);
        assert!(matches!(came, Asked::Declined), "{came:?}");
        let write = Operation::Write {
            target: trim(),
            value: Value::dword(0),
        };
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0][0], write, "TRIM first: the optimise trims");
        assert_eq!(asks[0][1..], work);
        let sys = AppSystem::through(Box::new(|_| Asked::Declined));
        assert!(!Ledger::open(&dir, &sys).unwrap().has(TRIM));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With UAC off every program has the full rights: VANTA started itself
    /// again for ever, and never opened.
    #[test]
    fn it_starts_again_without_the_rights_once_and_only_where_it_can() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert!(goes_down(&args(&["--background"]), true));
        assert!(!goes_down(&args(&["--background"]), false));
        assert!(!goes_down(&args(&["--background", WENT_DOWN]), true));
    }

    /// One flag of Windows, wherever the target says.
    struct One(bool);

    impl System for One {
        fn read(&self, _: &Target) -> Result<Value, String> {
            Ok(Value::Flag { on: self.0 })
        }
        fn write(&mut self, changes: &[Change]) -> Vec<Option<String>> {
            for c in changes {
                self.0 = matches!(c.value, Value::Flag { on: true });
            }
            vec![None; changes.len()]
        }
    }

    /// Off in VANTA, on again in Task Manager, off again in VANTA: that
    /// click went back to on, as it was before VANTA, and nothing was said.
    #[test]
    fn a_switch_does_what_is_asked_whatever_changed_outside() {
        let mut ledger = Ledger::default();
        let mut windows = One(true);
        let mut ask = |windows: &mut One, on: bool| {
            let change = Change {
                target: Target::Task {
                    path: r"\Vendor\Update".to_owned(),
                },
                value: Value::Flag { on },
            };
            let gives = |v: &Value| *v == Value::Flag { on };
            assert_eq!(
                switch_in(&mut ledger, windows, "startup:task", change, gives),
                Ok(())
            );
            ledger.entries().len()
        };
        assert_eq!(ask(&mut windows, false), 1);
        assert!(!windows.0);
        windows.0 = true;
        assert_eq!(ask(&mut windows, false), 1, "what was first is still known");
        assert!(!windows.0, "off, as asked");
        assert_eq!(ask(&mut windows, true), 0, "as it was: nothing is VANTA's");
        assert!(windows.0);
    }

    /// Turned off and on again, a tweak Windows has on by itself (Game
    /// Mode) leaves nothing behind: no value, and no record of a change.
    #[test]
    fn a_tweak_that_was_on_comes_back_as_it_was() {
        let dir = std::env::temp_dir().join(format!("vanta-was-on-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut windows = ledger::Memory::default();
        let t = catalog::find("game_mode_on").unwrap();
        let place = ledger::tweak_changes(&t, true)[0].target.clone();
        let other = catalog::find("game_dvr_off").unwrap();
        let turn = |windows: &mut ledger::Memory, t: &Tweak, on: bool| {
            let mut ledger = Ledger::open(&dir, windows).unwrap();
            let edit = tweak_edit(&ledger, t, on);
            assert!(ledger.edit(windows, &[edit]).is_empty());
            ledger.entries().len()
        };
        for before in [Value::Missing, Value::dword(1)] {
            windows.state.insert(place.clone(), before.clone());
            assert!(turn(&mut windows, &t, false) > 0);
            assert_eq!(windows.get(&place), Value::dword(0));
            assert_eq!(turn(&mut windows, &t, true), 0, "nothing of VANTA's");
            assert_eq!(windows.get(&place), before);
        }
        // Off before: on is VANTA's doing, and stays so when asked twice.
        windows.state.insert(place.clone(), Value::dword(0));
        assert!(turn(&mut windows, &t, true) > 0);
        assert!(turn(&mut windows, &t, true) > 0);
        assert_eq!(windows.get(&place), Value::dword(1));
        assert_eq!(turn(&mut windows, &t, false), 0);
        assert_eq!(windows.get(&place), Value::dword(0));
        // One that Windows does not have on by itself.
        assert!(turn(&mut windows, &other, true) > 0);
        assert!(turn(&mut windows, &other, true) > 0);
        assert_eq!(turn(&mut windows, &other, false), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn bytes(r: &Request) -> (Vec<u8>, String) {
        let b = serde_json::to_vec(r).unwrap();
        let id = hex(&sha256(&b));
        (b, id)
    }

    /// The writes that turn tweak `id` on, or off.
    fn writes(id: &str, on: bool) -> Vec<Operation> {
        ledger::tweak_changes(&catalog::find(id).unwrap(), on)
            .into_iter()
            .map(|c| Operation::Write {
                target: c.target,
                value: c.value,
            })
            .collect()
    }

    fn on(id: &str) -> Operation {
        writes(id, true).remove(0)
    }

    #[test]
    fn sha256_is_sha256() {
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn a_request_of_machine_tweaks_is_taken() {
        let mut operations = Vec::new();
        for id in [
            "long_paths_on",
            "sysmain_off",
            "search_index_off",
            "hibernate_off",
        ] {
            operations.extend(writes(id, true));
            operations.extend(writes(id, false));
        }
        // What was there before, of any kind, and nothing.
        let Operation::Write { target, .. } = on("long_paths_on") else {
            unreachable!("a write")
        };
        for value in [
            Value::Missing,
            Value::Registry {
                kind: 3,
                bytes: vec![1, 2],
            },
        ] {
            operations.push(Operation::Write {
                target: target.clone(),
                value,
            });
        }
        let r = Request {
            version: VERSION,
            operations,
            user: String::new(),
        };
        let (b, id) = bytes(&r);
        assert_eq!(check(&b, &id), Ok(r));
    }

    /// What 0.1.0 changed with rights, put back from the ledger: the
    /// shortcut arrow's picture, and the icons of every user's shortcuts
    /// (their desktop, their Start menu).
    #[test]
    fn a_request_of_0_1_0_s_places_is_taken() {
        let public = std::env::var("PUBLIC").unwrap();
        let data = std::env::var("ProgramData").unwrap();
        let icon = |path: String| Operation::Write {
            target: Target::ShortcutIcon { path: path.into() },
            value: Value::Icon {
                path: r"C:\Windows\System32\shell32.dll".into(),
                index: 3,
            },
        };
        let r = Request {
            version: VERSION,
            user: String::new(),
            operations: vec![
                Operation::Write {
                    target: ledger::migrate::shortcut_arrows(),
                    value: Value::Missing,
                },
                icon(format!(r"{public}\Desktop\Steam.lnk")),
                icon(format!(
                    r"{}\Microsoft\Windows\Start Menu\Programs\App.lnk",
                    data.to_lowercase()
                )),
                Operation::Write {
                    target: Target::ShortcutIcon {
                        path: format!(r"{public}\Desktop\Steam.lnk").into(),
                    },
                    value: Value::Missing,
                },
            ],
        };
        let (b, id) = bytes(&r);
        assert_eq!(check(&b, &id), Ok(r));
    }

    #[test]
    fn the_format_is_as_written() {
        let r = Request {
            version: VERSION,
            operations: vec![on("long_paths_on")],
            user: String::new(),
        };
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            r#"{"version":5,"operations":[{"op":"write","target":{"type":"registry","hive":"machine","key":"SYSTEM\\CurrentControlSet\\Control\\FileSystem","name":"LongPathsEnabled"},"value":{"type":"registry","kind":4,"bytes":[1,0,0,0]}}]}"#
        );
    }

    #[test]
    fn a_changed_file_is_refused() {
        let (mut b, id) = bytes(&Request {
            version: VERSION,
            operations: vec![on("long_paths_on")],
            user: String::new(),
        });
        let at = b.len() - 3;
        b[at] ^= 1;
        assert_eq!(check(&b, &id), Err(Exit::Hash));
    }

    #[test]
    fn nothing_outside_the_set_is_taken() {
        let refused = |text: &str| {
            let b = text.as_bytes();
            assert_eq!(check(b, &hex(&sha256(b))), Err(Exit::NotARequest), "{text}");
        };
        let write = |target: &str, value: &str| {
            format!(
                r#"{{"version":5,"operations":[{{"op":"write","target":{target},"value":{value}}}]}}"#
            )
        };
        let long_paths = r#"{"type":"registry","hive":"machine","key":"SYSTEM\\CurrentControlSet\\Control\\FileSystem","name":"LongPathsEnabled"}"#;
        let one = r#"{"type":"registry","kind":4,"bytes":[1,0,0,0]}"#;
        let sysmain = r#"{"type":"service","name":"SysMain"}"#;
        let taken = write(long_paths, one);
        assert!(check(taken.as_bytes(), &hex(&sha256(taken.as_bytes()))).is_ok());
        // A fixed volume optimised: a letter, nothing else.
        let optimise = r#"{"version":5,"operations":[{"op":"optimise","volume":"C"}]}"#;
        assert!(check(optimise.as_bytes(), &hex(&sha256(optimise.as_bytes()))).is_ok());
        refused(&optimise.replace(r#""C""#, r#""c""#));
        refused(&optimise.replace(r#""C""#, r#""1""#));
        refused(&optimise.replace(r#""C""#, r#""C: /X""#));
        refused(&optimise.replace(r#""C"}"#, r#""C","args":"/X"}"#));
        // A Cleanup row's machine part: its name only, never a path.
        // Looked over and mended: a letter too.
        let mend = r#"{"version":5,"operations":[{"op":"mend","volume":"D"}]}"#;
        assert!(check(mend.as_bytes(), &hex(&sha256(mend.as_bytes()))).is_ok());
        refused(&mend.replace(r#""D""#, r#""d""#));
        refused(&mend.replace(r#""D""#, r#""D: /f""#));
        let clean = r#"{"version":5,"operations":[{"op":"clean","what":"windows-old"}]}"#;
        assert!(check(clean.as_bytes(), &hex(&sha256(clean.as_bytes()))).is_ok());
        for what in [
            "temp",
            "downloads",
            "recycle-bin",
            "browser-edge",
            r"C:\\Users",
        ] {
            refused(&clean.replace("windows-old", what));
        }
        refused(&clean.replace(r#""windows-old"}"#, r#""windows-old","path":"C:\\"}"#));
        // Not an operation of the set.
        refused(r#"{"version":5,"operations":[{"op":"run","command":"cmd /c whoami"}]}"#);
        refused(r#"{"version":5,"operations":[{"op":"tweak-on","id":"long_paths_on"}]}"#);
        // A field the set does not have.
        refused(&taken.replace(r#""value""#, r#""path":"x","value""#));
        refused(&taken.replace(
            r#""name":"LongPathsEnabled""#,
            r#""name":"LongPathsEnabled","x":1"#,
        ));
        refused(&taken.replace(r#"]}"#, r#"],"run":"x"}"#));
        // No catalog tweak's place.
        refused(&write(
            &long_paths.replace("LongPathsEnabled", "Other"),
            one,
        ));
        refused(&write(
            &long_paths.replace("FileSystem", "FileSystem\\\\X"),
            one,
        ));
        refused(&write(
            r#"{"type":"service","name":"EventLog"}"#,
            r#"{"type":"start","code":4,"delayed":false}"#,
        ));
        refused(&write(
            r#"{"type":"file","path":"C:\\Windows\\win.ini"}"#,
            r#"{"type":"missing"}"#,
        ));
        refused(&write(
            r#"{"type":"tweak-command","tweak":"no_such_tweak"}"#,
            r#"{"type":"flag","on":true}"#,
        ));
        // A catalog tweak's place, but the user's own: no rights needed.
        refused(&write(
            r#"{"type":"registry","hive":"user","key":"System\\GameConfigStore","name":"GameDVR_FSEBehaviorMode"}"#,
            one,
        ));
        // A shortcut of the user's own, or one that climbs out of every
        // user's folders; another machine icon than the arrow's; a
        // shortcut of every user's with a value it cannot hold.
        let icon = r#"{"type":"icon","path":"C:\\Windows\\System32\\shell32.dll","index":3}"#;
        let escaped = |var: &str| std::env::var(var).unwrap().replace('\\', "\\\\");
        let (profile, public) = (escaped("USERPROFILE"), escaped("PUBLIC"));
        let link = |path: String| format!(r#"{{"type":"shortcut-icon","path":"{path}"}}"#);
        refused(&write(&link(format!(r"{profile}\\Desktop\\a.lnk")), icon));
        refused(&write(
            &link(format!(r"{public}\\..\\..\\Windows\\a.lnk")),
            icon,
        ));
        refused(&write(
            r#"{"type":"registry","hive":"machine","key":"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Shell Icons","name":"3"}"#,
            r#"{"type":"missing"}"#,
        ));
        refused(&write(&link(format!(r"{public}\\Desktop\\a.lnk")), one));
        // Values the place cannot hold.
        refused(&write(
            long_paths,
            r#"{"type":"registry","kind":6,"bytes":[]}"#,
        ));
        refused(&write(long_paths, r#"{"type":"flag","on":true}"#));
        refused(&write(
            sysmain,
            r#"{"type":"start","code":7,"delayed":false}"#,
        ));
        refused(&write(
            sysmain,
            r#"{"type":"start","code":4,"delayed":true}"#,
        ));
        refused(&write(sysmain, r#"{"type":"missing"}"#));
        // Another version, or nothing to do.
        refused(&taken.replace(r#""version":5"#, r#""version":4"#));
        refused(r#"{"version":5,"operations":[]}"#);
        refused("not json");
    }

    #[test]
    fn the_task_does_nothing_without_rights_or_with_wrong_arguments() {
        let (b, id) = bytes(&Request {
            version: VERSION,
            operations: vec![on("long_paths_on")],
            user: String::new(),
        });
        let dir = std::env::temp_dir().join(format!("vanta-elevated-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{id}.json"));
        std::fs::write(&path, &b).unwrap();
        let p = path.to_string_lossy().into_owned();
        assert_eq!(serve_as(&[id.clone(), p.clone()], false), Exit::NotElevated);
        assert_eq!(serve_as(std::slice::from_ref(&id), true), Exit::Arguments);
        assert_eq!(serve_as(&["ABC".into(), p.clone()], true), Exit::Arguments);
        assert_eq!(
            serve_as(&[id.to_uppercase(), p.clone()], true),
            Exit::Arguments
        );
        let missing = dir.join("missing.json").to_string_lossy().into_owned();
        assert_eq!(serve_as(&[id.clone(), missing], true), Exit::Unreadable);
        std::fs::write(&path, vec![b' '; (LARGEST + 1) as usize]).unwrap();
        assert_eq!(serve_as(&[id.clone(), p.clone()], true), Exit::Unreadable);
        std::fs::write(&path, b"{}").unwrap();
        assert_eq!(serve_as(&[id, p], true), Exit::Hash);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The user's own policy, asked for by another account than the one
    /// that answered the prompt: nothing is written.
    #[test]
    fn a_users_policy_is_written_only_for_that_user() {
        let request = |user: &str| Request {
            version: VERSION,
            operations: vec![on("click_to_do_off")],
            user: user.to_owned(),
        };
        let (b, id) = bytes(&request("01020304"));
        assert_eq!(check(&b, &id), Ok(request("01020304")));
        let dir = std::env::temp_dir().join(format!("vanta-elevated-user-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{id}.json"));
        std::fs::write(&path, &b).unwrap();
        let p = path.to_string_lossy().into_owned();
        assert_eq!(serve_as(&[id, p], true), Exit::OtherUser);
        let _ = std::fs::remove_dir_all(&dir);
        let me = user_sid().unwrap();
        assert!(me.len() >= 12 && me[0] == 1, "{me:?}");
    }

    #[test]
    fn exit_codes_read_back() {
        for e in [
            Exit::Done,
            Exit::NotElevated,
            Exit::Arguments,
            Exit::Unreadable,
            Exit::Hash,
            Exit::NotARequest,
            Exit::Failed,
        ] {
            assert_eq!(Exit::from_code(e as u32), Some(e));
        }
        assert_eq!(Exit::from_code(101), None);
    }

    #[test]
    fn the_command_line_quotes_what_has_spaces() {
        assert_eq!(
            command_line(&[ARG, "ab", r"C:\Users\A B\x.json"]),
            r#"--elevated-task ab "C:\Users\A B\x.json""#
        );
    }
}
