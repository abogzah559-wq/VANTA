//! Running as administrator, asked once.
//!
//! The first start asks Windows once; the elevated copy then saves a task
//! in the Task Scheduler ("3zT Rig\Run") that starts 3zT Rig with the
//! highest rights. Every later start — the shortcut, Windows' start-up —
//! runs that task instead, which Windows allows without asking again.
//! Tweaks and the Game Optimizer then apply without a prompt.
//!
//! A local build (under `target\`) never does any of this.

use std::path::{Path, PathBuf};

const TASK: &str = r"3zT Rig\Run";
/// Passed by the task, so the elevated copy knows to read the saved
/// arguments.
const FROM_TASK: &str = "--from-task";

/// The arguments the start that ran the task was given.
fn args_file(dir: &Path) -> PathBuf {
    dir.join("launch-args.txt")
}

/// Written when the prompt was declined: not asked again.
fn declined_file(dir: &Path) -> PathBuf {
    dir.join("elevation-declined")
}

static ARGS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// This start's arguments (those given to the start that ran the task,
/// when the task started this copy).
pub fn args() -> Vec<String> {
    ARGS.get()
        .cloned()
        .unwrap_or_else(|| std::env::args().collect())
}

/// What `main` should do with this start.
pub enum Start {
    /// Carry on, with these arguments.
    Continue(Vec<String>),
    /// An elevated copy is starting: this one exits.
    Exit,
}

/// Decides how this start runs: elevated through the task, elevated after
/// the one prompt, or as it is.
pub fn start(dir: &Path, args: Vec<String>) -> Start {
    #[cfg(windows)]
    let start = win::start(dir, args);
    #[cfg(not(windows))]
    let start = {
        let _ = dir;
        Start::Continue(args)
    };
    if let Start::Continue(a) = &start {
        let _ = ARGS.set(a.clone());
    }
    start
}

/// True when this copy runs as administrator (read once).
pub fn is_elevated() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        #[cfg(windows)]
        {
            win::is_elevated()
        }
        #[cfg(not(windows))]
        false
    })
}

/// The arguments a start may pass on to the elevated copy.
fn safe_arg(a: &str) -> bool {
    a == "--background"
        || a.strip_prefix("--just-updated=").is_some_and(|v| {
            !v.is_empty()
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        })
}

fn is_local_build(exe: &Path) -> bool {
    exe.components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case("target"))
}

/// The arguments without the program's own path and the task's marker.
fn user_args(args: &[String]) -> Vec<String> {
    args.iter()
        .skip(1)
        .filter(|a| a.as_str() != FROM_TASK)
        .cloned()
        .collect()
}

/// The task as Task Scheduler XML: no trigger of its own, the highest
/// rights, never stopped, may run on battery.
fn task_xml(exe: &Path) -> String {
    let exe = exe.display().to_string().replace('&', "&amp;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts 3zT Rig with administrator rights, so it never has to ask again.</Description></RegistrationInfo>
  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
    <AllowStartOnDemand>true</AllowStartOnDemand>
  </Settings>
  <Actions Context="Author"><Exec><Command>"{exe}"</Command><Arguments>{FROM_TASK}</Arguments></Exec></Actions>
</Task>"#
    )
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const NO_WINDOW: u32 = 0x0800_0000;

    pub fn is_elevated() -> bool {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        // SAFETY: the token is opened for querying and closed; the struct is
        // sized for the class asked.
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut e = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut e as *mut _ as *mut _),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && e.TokenIsElevated != 0
        }
    }

    fn schtasks(args: &[&str]) -> bool {
        Command::new(tzt_core::tweaks::system_tool("schtasks"))
            .args(args)
            .creation_flags(NO_WINDOW)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// Saves (or updates) the task; needs administrator rights.
    fn save_task(dir: &Path, exe: &Path) -> bool {
        let file = dir.join("run-task.xml");
        // Task Scheduler reads the file as UTF-16, as the XML says.
        let mut bytes = vec![0xFF, 0xFE];
        for u in task_xml(exe).encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        if std::fs::write(&file, bytes).is_err() {
            return false;
        }
        let ok = schtasks(&[
            "/Create",
            "/TN",
            TASK,
            "/XML",
            &file.to_string_lossy(),
            "/F",
        ]);
        let _ = std::fs::remove_file(&file);
        ok
    }

    /// The task's program, when it exists.
    fn task_program() -> Option<String> {
        let out = Command::new(tzt_core::tweaks::system_tool("schtasks"))
            .args(["/Query", "/TN", TASK, "/XML"])
            .creation_flags(NO_WINDOW)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let xml = String::from_utf8_lossy(&out.stdout);
        let start = xml.find("<Command>")? + "<Command>".len();
        let end = xml[start..].find("</Command>")? + start;
        Some(
            xml[start..end]
                .trim()
                .trim_matches('"')
                .replace("&amp;", "&"),
        )
    }

    /// Asks Windows once to start this program as administrator.
    fn ask(args: &[String]) -> bool {
        use windows::core::{w, HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let exe = HSTRING::from(exe.as_os_str());
        let params: Vec<String> = args.iter().map(|a| format!("\"{a}\"")).collect();
        let params = HSTRING::from(params.join(" "));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            nShow: 1,
            ..Default::default()
        };
        // SAFETY: the strings outlive the call.
        unsafe { ShellExecuteExW(&mut info) }.is_ok()
    }

    pub fn start(dir: &Path, args: Vec<String>) -> Start {
        let Ok(exe) = std::env::current_exe() else {
            return Start::Continue(args);
        };
        let from_task = args.iter().any(|a| a == FROM_TASK);
        if is_local_build(&exe) {
            return Start::Continue(args);
        }
        // The installer (already administrator) saves the task, so the
        // first start doesn't ask either.
        if args.iter().any(|a| a == "--register-task") {
            if is_elevated() {
                let _ = std::fs::create_dir_all(dir);
                let _ = save_task(dir, &exe);
            }
            return Start::Exit;
        }
        if is_elevated() {
            // Started by the task: its arguments wait in the file.
            let mut args = args;
            if from_task {
                let saved = std::fs::read_to_string(args_file(dir)).unwrap_or_default();
                let _ = std::fs::remove_file(args_file(dir));
                args.retain(|a| a != FROM_TASK);
                // Only what a start can ask for by itself: the file is
                // writable without administrator rights, so nothing in it
                // may reach the elevated helpers (`--tweaks`, the task).
                args.extend(saved.lines().filter(|l| safe_arg(l)).map(str::to_owned));
            }
            // Keep the task pointing at this copy (a moved install, an update).
            let here = exe.to_string_lossy().to_string();
            if task_program().is_none_or(|p| !p.eq_ignore_ascii_case(&here)) {
                let _ = save_task(dir, &exe);
            }
            let _ = std::fs::remove_file(declined_file(dir));
            return Start::Continue(args);
        }
        let _ = std::fs::create_dir_all(dir);
        // The task exists: run it, with this start's arguments, and step aside.
        if task_program().is_some() {
            let _ = std::fs::write(args_file(dir), user_args(&args).join("\n"));
            if schtasks(&["/Run", "/TN", TASK]) {
                return Start::Exit;
            }
            let _ = std::fs::remove_file(args_file(dir));
        }
        // No task yet: ask once (not again if it was declined).
        if !declined_file(dir).exists() {
            if ask(&user_args(&args)) {
                return Start::Exit;
            }
            let _ = std::fs::write(declined_file(dir), b"");
        }
        Start::Continue(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_is_not_passed_on() {
        let args: Vec<String> = ["app.exe", "--from-task", "--background"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(user_args(&args), vec!["--background".to_string()]);
    }

    #[test]
    fn only_harmless_arguments_pass_to_the_elevated_copy() {
        assert!(safe_arg("--background"));
        assert!(safe_arg("--just-updated=1.6.0"));
        assert!(!safe_arg("--tweaks"));
        assert!(!safe_arg(r"C:\x\request.json"));
        assert!(!safe_arg("--register-task"));
        assert!(!safe_arg("--just-updated=1.0;calc"));
    }

    #[test]
    fn local_builds_never_elevate() {
        assert!(is_local_build(Path::new(
            r"C:\src\3zT-Rig\target\debug\3zt-rig.exe"
        )));
        assert!(!is_local_build(Path::new(
            r"C:\Program Files\3zT Rig\3zt-rig.exe"
        )));
    }

    #[test]
    fn the_task_runs_highest_with_its_marker() {
        let xml = task_xml(Path::new(r"C:\Program Files\3zT Rig\3zt-rig.exe"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<Arguments>--from-task</Arguments>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
    }
}
