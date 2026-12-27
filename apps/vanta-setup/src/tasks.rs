//! Scheduled tasks to take away: everyone's start with Windows, and what
//! earlier versions had.
//!
//! `#![allow(unsafe_code)]`: the Task Scheduler is COM.
#![allow(unsafe_code)]

use windows::core::{Interface, Result, BSTR, HRESULT};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, ITaskFolder, ITaskService, TaskScheduler, TASK_ENUM_HIDDEN,
};
use windows::Win32::System::Variant::VARIANT;

/// VANTA's folder in the Task Scheduler.
const FOLDER: &str = r"\VANTA";

/// Earlier versions' tasks: folder, name.
const OLD: [(&str, &str); 4] = [
    (FOLDER, "Run"),
    (FOLDER, "LibreHardwareMonitor"),
    (r"\TztRig", "LibreHardwareMonitor"),
    (ROOT, "LibreHardwareMonitor"),
];

/// The folder every program may put its tasks in.
const ROOT: &str = r"\";

fn missing(e: &windows::core::Error) -> bool {
    [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
        .iter()
        .any(|w| e.code() == HRESULT::from_win32(w.0))
}

/// Runs `f` with the Task Scheduler, on a thread that has COM for it.
fn with<T: Send>(
    f: impl FnOnce(&ITaskService) -> Result<T> + Send,
) -> std::result::Result<T, String> {
    let asked = std::thread::scope(|s| {
        s.spawn(|| {
            // SAFETY: COM starts and ends on this thread; empty VARIANTs
            // for this computer and this account.
            unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                let done = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).and_then(
                    |service: ITaskService| {
                        let none = VARIANT::default();
                        service.Connect(&none, &none, &none, &none)?;
                        f(&service)
                    },
                );
                CoUninitialize();
                done
            }
        })
        .join()
    });
    match asked {
        Ok(Ok(t)) => Ok(t),
        Ok(Err(e)) => Err(format!("{} ({:#010x})", e.message(), e.code().0)),
        Err(_) => Err("the Task Scheduler was not asked".to_owned()),
    }
}

/// `folder`, when it is there.
fn folder(service: &ITaskService, path: &str) -> Result<Option<ITaskFolder>> {
    // SAFETY: a COM call on a live service.
    match unsafe { service.GetFolder(&BSTR::from(path)) } {
        Ok(f) => Ok(Some(f)),
        Err(e) if missing(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether `program` is one of VANTA's or of its first versions: the
/// LibreHardwareMonitor program itself makes a task of that name too.
fn is_ours(program: &str) -> bool {
    std::path::Path::new(program.trim_matches('"'))
        .components()
        .any(|c| {
            let name = c.as_os_str();
            name.eq_ignore_ascii_case("VANTA") || name.eq_ignore_ascii_case("TztRig")
        })
}

/// The program the task `name` starts.
fn program(folder: &ITaskFolder, name: &str) -> Result<String> {
    // SAFETY: COM calls on live objects; actions are counted from 1.
    unsafe {
        let task = folder.GetTask(&BSTR::from(name))?;
        let action = task.Definition()?.Actions()?.get_Item(1)?;
        let mut path = BSTR::new();
        action.cast::<IExecAction>()?.Path(&mut path)?;
        Ok(path.to_string())
    }
}

/// Takes earlier versions' tasks away; the first that would not go.
pub fn remove_old() -> std::result::Result<(), String> {
    with(|service| {
        for (path, name) in OLD {
            if let Some(f) = folder(service, path)? {
                if path == ROOT && !program(&f, name).is_ok_and(|p| is_ours(&p)) {
                    continue;
                }
                // SAFETY: a COM call on a live folder.
                match unsafe { f.DeleteTask(&BSTR::from(name), 0) } {
                    Err(e) if !missing(&e) => return Err(e),
                    _ => {}
                }
            }
        }
        Ok(())
    })
}

/// Takes every task of VANTA's away, of every user, and their folder.
pub fn remove_all() -> std::result::Result<(), String> {
    remove_old()?;
    with(|service| {
        let Some(ours) = folder(service, FOLDER)? else {
            return Ok(());
        };
        // SAFETY: COM calls on live objects; items are counted from 1.
        unsafe {
            let all = ours.GetTasks(TASK_ENUM_HIDDEN.0)?;
            let names = (1..=all.Count()?)
                .map(|i| all.get_Item(&VARIANT::from(i))?.Name())
                .collect::<Result<Vec<BSTR>>>()?;
            for name in names {
                ours.DeleteTask(&name, 0)?;
            }
            folder(service, r"\")?.map_or(Ok(()), |root| {
                root.DeleteFolder(&BSTR::from(FOLDER.trim_start_matches('\\')), 0)
            })
        }
    })
}

#[cfg(test)]
mod tests {
    /// LibreHardwareMonitor's own "Run on startup" makes a task of the same
    /// name: VANTA's setup took it away.
    #[test]
    fn a_task_of_another_program_is_left() {
        let is = super::is_ours;
        assert!(is(
            r#""C:\Program Files\VANTA\lhm\LibreHardwareMonitor.exe""#
        ));
        assert!(is(r"C:\Program Files\TztRig\lhm\LibreHardwareMonitor.exe"));
        assert!(!is(
            r"D:\Tools\LibreHardwareMonitor\LibreHardwareMonitor.exe"
        ));
        assert!(!is(r"D:\Tools\VANTAGE\x.exe"));
        assert!(!is(""));
    }
}
