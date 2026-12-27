//! VANTA's programs that run from a folder: found by where they are, never
//! by name alone, so that another copy (a development build) is left alone.
//!
//! `#![allow(unsafe_code)]`: Windows' list of processes has no safe
//! wrapper.
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vanta_core::files;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by this module, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The program of the process `id`, by the name its file has now.
pub fn program(id: u32) -> Option<PathBuf> {
    // SAFETY: the handle is closed by its owner; the buffer is as long as
    // it is said to be.
    unsafe {
        let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?);
        let mut name = vec![0u16; 32_768];
        let mut len = name.len() as u32;
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_FORMAT(0),
            PWSTR(name.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &name[..len as usize],
        )))
    }
}

/// The processes whose program is one of VANTA's in `dir`, with its name.
pub fn of(dir: &Path) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    let wanted: Vec<&str> = files::programs().collect();
    // SAFETY: the snapshot is closed by its owner; the entry says its size,
    // as Windows asks.
    unsafe {
        let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let all = Handle(all);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(all.0, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            let ours = wanted.iter().any(|w| w.eq_ignore_ascii_case(&name));
            if ours && program(entry.th32ProcessID).is_some_and(|p| lies_in(&p, dir)) {
                found.push((entry.th32ProcessID, name));
            }
            more = Process32NextW(all.0, &mut entry).is_ok();
        }
    }
    found
}

/// Whether `file` is right in `dir`.
fn lies_in(file: &Path, dir: &Path) -> bool {
    file.parent().is_some_and(|p| {
        p.to_string_lossy()
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(dir.to_string_lossy().trim_end_matches('\\'))
    })
}

fn end(id: u32) {
    // SAFETY: the handle is closed by its owner; the process is one of
    // VANTA's, found just now.
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, id) {
            let process = Handle(process);
            if TerminateProcess(process.0, 1).is_ok() {
                WaitForSingleObject(process.0, 3_000);
            }
        }
    }
}

/// Ends what still runs of VANTA from `dir`. VANTA itself goes first: its
/// guard then gives Windows back what VANTA held and starts it again, and
/// both go in the next round. An error names what does not end.
pub fn end_all(dir: &Path) -> Result<(), String> {
    let until = Instant::now() + Duration::from_secs(15);
    let mut quiet = 0;
    loop {
        let runs = of(dir);
        if runs.is_empty() {
            // Twice in a row: a guard may be about to start VANTA.
            quiet += 1;
            if quiet == 2 {
                return Ok(());
            }
        } else {
            quiet = 0;
            if Instant::now() > until {
                let names: Vec<String> = runs.into_iter().map(|(_, n)| n).collect();
                return Err(format!("still running: {}", names.join(", ")));
            }
            let first: Vec<u32> = runs
                .iter()
                .filter(|(_, n)| n.eq_ignore_ascii_case(files::PROGRAM))
                .map(|(id, _)| *id)
                .collect();
            if first.is_empty() {
                runs.iter().for_each(|(id, _)| end(*id));
            } else {
                first.into_iter().for_each(end);
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// What a stand-in does: nothing, until it is ended.
    #[test]
    #[ignore = "run by `stand_in`, in a process of its own"]
    fn waits_to_be_ended() {
        std::thread::sleep(Duration::from_secs(60));
    }

    /// This test program at `to`, running and doing nothing.
    pub(crate) fn stand_in(to: &Path) -> std::process::Child {
        std::fs::copy(std::env::current_exe().unwrap(), to).unwrap();
        std::process::Command::new(to)
            .args([
                "--ignored",
                "--exact",
                "processes::tests::waits_to_be_ended",
            ])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn a_program_is_found_by_its_folder_and_ended() {
        let dir = std::env::temp_dir().join(format!("vanta-setup-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let runs = ["vanta.exe", "vanta-video.exe"].map(|name| stand_in(&dir.join(name)));
        let mut names: Vec<String> = of(&dir).into_iter().map(|(_, n)| n).collect();
        names.sort();
        assert_eq!(names, ["vanta-video.exe", "vanta.exe"]);
        assert!(of(&dir.join("other")).is_empty(), "only that folder's");
        // Moved while it runs, and another put in its place: told apart.
        let video = dir.join("vanta-video.exe");
        std::fs::rename(&video, dir.join("moved.exe")).unwrap();
        std::fs::write(&video, "another").unwrap();
        let now = program(runs[1].id()).unwrap();
        assert!(now.ends_with("moved.exe"), "{}", now.display());
        std::fs::remove_file(&video).unwrap();
        std::fs::rename(dir.join("moved.exe"), &video).unwrap();
        end_all(&dir).unwrap();
        assert!(of(&dir).is_empty());
        for mut r in runs {
            let _ = r.wait();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
