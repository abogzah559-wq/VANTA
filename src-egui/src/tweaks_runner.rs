//! Running tweaks and the Game Optimizer from the app: the changes that
//! need no administrator rights are made here at once; the rest go to the
//! app started again as administrator (`--tweaks <request>`), one Windows
//! prompt for all of them, waited for on a thread so the window never
//! stops responding.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tzt_core::tweaks::{self, Request};

/// What a run is doing, for the page.
#[derive(Debug, Clone, Default)]
pub struct Job {
    pub running: bool,
    /// "phase|count" from the helper while the optimizer works.
    pub progress: String,
    /// What failed, once done (empty = all went well).
    pub failed: Option<Vec<String>>,
    /// The optimizer step this job is (0 = tweaks).
    pub step: u8,
}

pub type Shared = Arc<Mutex<Job>>;

fn request_file(dir: &Path) -> PathBuf {
    dir.join("tweaks-request.json")
}

/// Starts a run on a thread; `job` follows it.
pub fn start(dir: &Path, req: Request, job: &Shared, ctx: eframe::egui::Context) {
    let dir = dir.to_path_buf();
    {
        let mut j = job.lock().unwrap_or_else(|e| e.into_inner());
        if j.running {
            return;
        }
        *j = Job {
            running: true,
            progress: String::new(),
            failed: None,
            step: req.optimizer_step.unwrap_or(0),
        };
    }
    let job = Arc::clone(job);
    std::thread::spawn(move || {
        let failed = run(&dir, req, &job, &ctx);
        let mut j = job.lock().unwrap_or_else(|e| e.into_inner());
        j.running = false;
        j.failed = Some(failed);
        ctx.request_repaint();
    });
}

fn run(dir: &Path, req: Request, job: &Shared, ctx: &eframe::egui::Context) -> Vec<String> {
    // Changes needing no rights: here, now.
    let (admin, user): (Vec<_>, Vec<_>) = req
        .changes
        .iter()
        .cloned()
        .partition(|(id, _)| tweaks::catalog::find(id).is_some_and(|t| t.admin()));
    let mut failed = if user.is_empty() {
        Vec::new()
    } else {
        tweaks::apply(dir, &user)
    };
    if admin.is_empty() && req.optimizer_step.is_none() {
        return failed;
    }
    let file = request_file(dir);
    let elevated = Request {
        changes: admin,
        optimizer_step: req.optimizer_step,
    };
    if std::fs::write(&file, serde_json::to_string(&elevated).unwrap_or_default()).is_err() {
        failed.push("couldn't write the request".into());
        return failed;
    }
    let result = file.with_extension("result.json");
    let progress = file.with_extension("progress.txt");
    let _ = std::fs::remove_file(&result);
    let _ = std::fs::remove_file(&progress);
    // Already administrator: the helper starts without a prompt.
    if crate::elevation::is_elevated() {
        let child = std::env::current_exe().and_then(|exe| {
            let mut cmd = std::process::Command::new(exe);
            cmd.arg("--tweaks").arg(&file);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.spawn()
        });
        match child {
            Ok(mut child) => {
                loop {
                    if let Ok(p) = std::fs::read_to_string(&progress) {
                        job.lock().unwrap_or_else(|e| e.into_inner()).progress = p;
                        ctx.request_repaint();
                    }
                    if !matches!(child.try_wait(), Ok(None)) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                match std::fs::read_to_string(&result)
                    .ok()
                    .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                {
                    Some(f) => failed.extend(f),
                    None => failed.push("the change didn't finish".into()),
                }
            }
            Err(e) => failed.push(e.to_string()),
        }
        let _ = std::fs::remove_file(&file);
        return failed;
    }
    match elevate(&file) {
        Ok(handle) => {
            // Follow the progress while the helper works.
            loop {
                if let Ok(p) = std::fs::read_to_string(&progress) {
                    job.lock().unwrap_or_else(|e| e.into_inner()).progress = p;
                    ctx.request_repaint();
                }
                if wait(handle, 250) {
                    break;
                }
            }
            match std::fs::read_to_string(&result)
                .ok()
                .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            {
                Some(f) => failed.extend(f),
                None => failed.push("the change didn't finish".into()),
            }
        }
        Err(e) => failed.push(e),
    }
    failed
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn elevate(request: &Path) -> Result<isize, String> {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(format!("--tweaks \"{}\"", request.display()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: 0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call; the process handle is waited
    // on and closed by `wait`.
    unsafe { ShellExecuteExW(&mut info) }
        .map_err(|_| "the administrator prompt was declined".to_string())?;
    Ok(info.hProcess.0 as isize)
}

/// Waits up to `ms` for the helper; true once it has ended (handle closed).
#[cfg(windows)]
#[allow(unsafe_code)]
fn wait(handle: isize, ms: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::WaitForSingleObject;
    let h = HANDLE(handle as *mut _);
    // SAFETY: the handle from ShellExecuteExW, closed once when done.
    unsafe {
        if WaitForSingleObject(h, ms) == WAIT_TIMEOUT {
            return false;
        }
        let _ = CloseHandle(h);
    }
    true
}

#[cfg(not(windows))]
fn elevate(_: &Path) -> Result<isize, String> {
    Err("Windows only".into())
}

#[cfg(not(windows))]
fn wait(_: isize, _: u32) -> bool {
    true
}

/// The helper works at low priority (processor and drive), so a deep
/// clean never slows the PC down.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn lower_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, SetPriorityClass, PROCESS_MODE_BACKGROUND_BEGIN,
    };
    // SAFETY: our own process.
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_BEGIN);
    }
}
