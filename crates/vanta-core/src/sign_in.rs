//! Start with Windows (`01` §4: `vanta.exe` starts at sign-in through a
//! scheduled task, not elevated).
//!
//! The task is the user's own, under `\VANTA` in the Task Scheduler, named
//! for them: it starts this copy with `--background` when they sign in,
//! with their own rights and no time limit, also on battery. The user, the
//! administrators and Windows may change it, nobody else (PowerToys' rule
//! for its own, `auto_start_helper.cpp`, MIT). Registering it needs no
//! administrator.
//!
//! 0.1.0 started from the `Run` key ([`crate::autostart`]): an installed
//! copy takes that over at its start ([`settle`]), with Windows' own switch
//! for it (Settings, Startup apps) as it was.
//!
//! A local build never touches either: it would point the user's sign-in
//! at a file the next build replaces.

use std::path::Path;

use crate::autostart;

/// Given to the copy Windows starts: it waits in the tray.
pub const BACKGROUND: &str = "--background";

/// The folder of VANTA's tasks.
const FOLDER: &str = r"\VANTA";

/// The user's task as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub program: String,
    pub on: bool,
}

/// What an installed copy does with what it finds at its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Settle {
    /// Register the task for this copy.
    put: bool,
    /// Take 0.1.0's `Run` value away.
    clear_run: bool,
}

/// `run`: 0.1.0's value, and whether Windows starts it.
fn plan(task: Option<&Entry>, run: Option<bool>, here: &str) -> Settle {
    let moved = |t: &Entry| t.on && !t.program.eq_ignore_ascii_case(here);
    Settle {
        put: task.map_or(run == Some(true), moved),
        clear_run: run.is_some(),
    }
}

/// The task as the Task Scheduler reads it, for the user `sid`.
fn definition(program: &Path, sid: &str) -> String {
    let program = program
        .display()
        .to_string()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Author>VANTA</Author><Description>Starts VANTA when you sign in. Its switch is in VANTA, General, "Start with Windows".</Description></RegistrationInfo>
  <Triggers><LogonTrigger><UserId>{sid}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="User"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="User"><Exec><Command>"{program}"</Command><Arguments>{BACKGROUND}</Arguments></Exec></Actions>
</Task>"#
    )
}

/// Who may change the task: Windows, the administrators and the user.
fn rights(sid: &str) -> String {
    format!("D:(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{sid})")
}

/// Whether this copy may start with Windows: not a local build.
pub fn can() -> bool {
    std::env::current_exe().is_ok_and(|exe| !autostart::is_cargo_build_artifact(&exe))
}

/// Whether Windows starts VANTA when the user signs in: through its task,
/// or through 0.1.0's `Run` value while there is no task.
pub fn starts() -> Result<bool, String> {
    Ok(match win::find()? {
        Some(task) => task.on,
        None => autostart::run_value() == Some(true),
    })
}

/// Starts VANTA with Windows, or not.
pub fn set(on: bool) -> Result<(), String> {
    if !can() {
        return Err("a local build does not start with Windows".into());
    }
    set_for(&std::env::current_exe().map_err(|e| e.to_string())?, on)
}

/// [`set`], for the VANTA `exe` (the installer).
pub fn set_for(exe: &Path, on: bool) -> Result<(), String> {
    if on {
        win::put(exe)?;
    } else {
        win::remove()?;
    }
    autostart::unregister_autostart()
}

/// At an installed copy's start: 0.1.0's `Run` value becomes the task, and
/// a task that starts another copy (VANTA was moved) starts this one.
pub fn settle() -> Result<(), String> {
    if !can() {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let task = win::find()?;
    let todo = plan(
        task.as_ref(),
        autostart::run_value(),
        &exe.display().to_string(),
    );
    if todo.put {
        win::put(&exe)?;
    }
    if todo.clear_run {
        autostart::unregister_autostart()?;
    }
    Ok(())
}

// `allow(unsafe_code)`: the Task Scheduler is COM, the user's identifier a
// token's; neither has a safe wrapper.
#[allow(unsafe_code)]
mod win {
    use std::path::Path;

    use windows::core::{Interface, BSTR, HRESULT, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, LocalFree, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE, HLOCAL,
    };
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::TaskScheduler::{
        IExecAction, IRegisteredTask, ITaskFolder, ITaskService, TaskScheduler,
        TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::Win32::System::Variant::VARIANT;

    use super::{definition, rights, Entry, FOLDER};

    fn said(e: &windows::core::Error) -> String {
        format!("{} ({:#010x})", e.message(), e.code().0)
    }

    /// Nothing there: not an error.
    fn missing(e: &windows::core::Error) -> bool {
        [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
            .iter()
            .any(|w| e.code() == HRESULT::from_win32(w.0))
    }

    /// COM on this thread while it lives (a thread that had it keeps it).
    struct Com(bool);

    impl Com {
        fn start() -> Com {
            // SAFETY: matched by CoUninitialize on this thread when it
            // succeeded; a thread of the other kind keeps its own.
            Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: the start above, on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// The user's security identifier, as text.
    pub(super) fn sid() -> Result<String, String> {
        struct Token(HANDLE);
        impl Drop for Token {
            fn drop(&mut self) {
                // SAFETY: this process's token, opened below, closed once.
                let _ = unsafe { CloseHandle(self.0) };
            }
        }
        // SAFETY: the token is opened for querying; the buffer, 8-byte
        // aligned, is as long as Windows asked for and outlives the
        // identifier read in it; the text is freed after it is copied.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(|e| said(&e))?;
            let token = Token(token);
            let mut len = 0u32;
            let _ = GetTokenInformation(token.0, TokenUser, None, 0, &mut len);
            let mut store = vec![0u64; (len as usize).div_ceil(8).max(1)];
            GetTokenInformation(
                token.0,
                TokenUser,
                Some(store.as_mut_ptr().cast()),
                len,
                &mut len,
            )
            .map_err(|e| said(&e))?;
            let user = &*store.as_ptr().cast::<TOKEN_USER>();
            let mut text = PWSTR::null();
            ConvertSidToStringSidW(user.User.Sid, &mut text).map_err(|e| said(&e))?;
            let sid = text.to_string().map_err(|e| e.to_string());
            LocalFree(Some(HLOCAL(text.0.cast())));
            sid
        }
    }

    /// The task's name: each user of the computer has their own.
    fn name() -> String {
        let user = std::env::var("USERNAME").unwrap_or_default();
        format!("Start VANTA for {user}")
    }

    fn service() -> Result<ITaskService, String> {
        // SAFETY: COM runs on this thread; empty VARIANTs for this
        // computer and this account.
        unsafe {
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| said(&e))?;
            let none = VARIANT::default();
            service
                .Connect(&none, &none, &none, &none)
                .map_err(|e| said(&e))?;
            Ok(service)
        }
    }

    fn folder(service: &ITaskService) -> windows::core::Result<ITaskFolder> {
        // SAFETY: a COM call on a live service.
        unsafe { service.GetFolder(&BSTR::from(FOLDER)) }
    }

    fn task() -> Result<Option<IRegisteredTask>, String> {
        let found = folder(&service()?).and_then(|f| {
            // SAFETY: a COM call on a live folder.
            unsafe { f.GetTask(&BSTR::from(name())) }
        });
        match found {
            Ok(t) => Ok(Some(t)),
            Err(e) if missing(&e) => Ok(None),
            Err(e) => Err(said(&e)),
        }
    }

    /// The program the task starts.
    fn program(task: &IRegisteredTask) -> windows::core::Result<String> {
        // SAFETY: COM calls on live objects; actions are counted from 1.
        unsafe {
            let action = task.Definition()?.Actions()?.get_Item(1)?;
            let mut path = BSTR::new();
            action.cast::<IExecAction>()?.Path(&mut path)?;
            Ok(path.to_string().trim_matches('"').to_owned())
        }
    }

    pub fn find() -> Result<Option<Entry>, String> {
        let _com = Com::start();
        let Some(task) = task()? else {
            return Ok(None);
        };
        Ok(Some(Entry {
            program: program(&task).unwrap_or_default(),
            // SAFETY: a COM call on a live task.
            on: unsafe { task.Enabled() }.map_err(|e| said(&e))?.as_bool(),
        }))
    }

    pub fn put(exe: &Path) -> Result<(), String> {
        let _com = Com::start();
        let sid = sid()?;
        let service = service()?;
        let folder = match folder(&service) {
            Ok(f) => f,
            // SAFETY: COM calls on live objects.
            Err(e) if missing(&e) => unsafe {
                service
                    .GetFolder(&BSTR::from(r"\"))
                    .and_then(|root| root.CreateFolder(&BSTR::from(FOLDER), &VARIANT::default()))
                    .map_err(|e| said(&e))?
            },
            Err(e) => return Err(said(&e)),
        };
        // SAFETY: a COM call on a live folder; no password: the task runs
        // only while the user is signed in.
        unsafe {
            folder.RegisterTask(
                &BSTR::from(name()),
                &BSTR::from(definition(exe, &sid)),
                TASK_CREATE_OR_UPDATE.0,
                &VARIANT::default(),
                &VARIANT::default(),
                TASK_LOGON_INTERACTIVE_TOKEN,
                &VARIANT::from(rights(&sid).as_str()),
            )
        }
        .map(drop)
        .map_err(|e| said(&e))
    }

    pub fn remove() -> Result<(), String> {
        let _com = Com::start();
        let removed = folder(&service()?).and_then(|f| {
            // SAFETY: a COM call on a live folder.
            unsafe { f.DeleteTask(&BSTR::from(name()), 0) }
        });
        match removed {
            Err(e) if !missing(&e) => Err(said(&e)),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: &str = r"C:\Program Files\VANTA\vanta.exe";

    fn entry(program: &str, on: bool) -> Entry {
        Entry {
            program: program.into(),
            on,
        }
    }

    #[test]
    fn the_task_starts_vanta_for_its_user_without_administrator_rights() {
        let sid = "S-1-5-21-1-2-3-1001";
        let xml = definition(Path::new(r"C:\Apps & <more>\vanta.exe"), sid);
        assert!(xml.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(xml.contains(&format!(
            "<LogonTrigger><UserId>{sid}</UserId></LogonTrigger>"
        )));
        assert!(xml.contains(r#"<Command>"C:\Apps &amp; &lt;more&gt;\vanta.exe"</Command>"#));
        assert!(xml.contains("<Arguments>--background</Arguments>"));
        // Never stopped after three days, nor kept from a laptop.
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(!rights(sid).contains("WD"), "nobody else may change it");
    }

    #[test]
    fn the_old_start_becomes_the_task_as_the_user_left_it() {
        let settle = |put, clear_run| Settle { put, clear_run };
        // 0.1.0's, on; and turned off in Windows' Startup apps.
        assert_eq!(plan(None, Some(true), HERE), settle(true, true));
        assert_eq!(plan(None, Some(false), HERE), settle(false, true));
        // Nothing anywhere: nothing is turned on.
        assert_eq!(plan(None, None, HERE), settle(false, false));
        // The task says it already.
        let here = entry(r"c:\program files\vanta\VANTA.exe", true);
        assert_eq!(plan(Some(&here), Some(true), HERE), settle(false, true));
        assert_eq!(plan(Some(&here), None, HERE), settle(false, false));
    }

    #[test]
    fn a_moved_vanta_starts_from_where_it_is() {
        let settle = |put| Settle {
            put,
            clear_run: false,
        };
        let there = |on| entry(r"D:\Old\vanta.exe", on);
        assert_eq!(plan(Some(&there(true)), None, HERE), settle(true));
        // Turned off by the user: left off.
        assert_eq!(plan(Some(&there(false)), None, HERE), settle(false));
    }

    #[test]
    fn a_local_build_leaves_the_sign_in_alone() {
        assert!(!can(), "tests run from the build's folder");
        assert!(set(true).is_err());
        assert!(settle().is_ok());
    }

    #[test]
    fn the_users_identifier_is_read() {
        let sid = win::sid().unwrap();
        assert!(sid.starts_with("S-1-5-21-") || sid.starts_with("S-1-12-1-"));
    }
}
