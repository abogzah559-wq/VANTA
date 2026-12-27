//! Windows' taskbar and Start show an app's new icon.
//!
//! Explorer draws a shortcut again once it is told of that shortcut
//! (`app_apply::refresh`), its taskbar only once it is told that icons
//! changed (`SHCNE_UPDATEIMAGE`), and even then it takes the picture it kept
//! of an app that had this icon before, unless what it keeps is emptied
//! first (`SHCNE_ASSOCCHANGED`). Start's list of all apps follows an app's first new icon and
//! keeps that one until Start itself starts again (seen on Windows 11
//! 26300; none of Explorer's signals reaches it), so its program is ended,
//! never while Start is open. Windows starts it again by itself.
#![allow(unsafe_code)] // Win32 below.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::{
    AppVisibility, IAppVisibility, SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNE_UPDATEIMAGE,
    SHCNF_DWORD, SHCNF_FLUSH, SHCNF_IDLIST,
};

use crate::app_list::Folders;
use crate::desktop_icons::Com;

/// Start's program, in Windows' own folder.
const START: &str = "StartMenuExperienceHost.exe";

/// How long an open Start is waited for. Then it keeps its pictures until
/// the next time: it is not closed under the user's hand.
const OPEN: Duration = Duration::from_secs(5);

/// Who has to be told that the icons of `changed` are others.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
struct Told {
    taskbar: bool,
    start: bool,
}

/// A shortcut's icon is on the taskbar when it is pinned there, and when it
/// is in Start: the button of a running app takes it from there.
fn told(folders: &Folders, changed: &[PathBuf]) -> Told {
    let lies_in = |dir: &Path| changed.iter().any(|p| is_under(p, dir));
    let start = folders.starts.iter().any(|(dir, _)| lies_in(dir));
    Told {
        taskbar: start || folders.taskbar.as_deref().is_some_and(lies_in),
        start,
    }
}

/// Whether `path` is somewhere in `dir`, as Windows compares names.
fn is_under(path: &Path, dir: &Path) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    lower(path).starts_with(lower(dir))
}

/// The shortcuts `changed` have other icons now: Windows' taskbar and Start
/// draw them. Blocks.
pub fn changed(folders: &Folders, changed: &[PathBuf]) {
    let told = told(folders, changed);
    if told.taskbar {
        // The numbers themselves are handed over, not where they are.
        let every = std::ptr::without_provenance(usize::MAX);
        // SAFETY: neither signal reads anything of this program's: the first
        // has no items, the second's are numbers.
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST | SHCNF_FLUSH, None, None);
            SHChangeNotify(SHCNE_UPDATEIMAGE, SHCNF_DWORD, Some(every), Some(every));
        }
    }
    if told.start {
        start_again();
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by this module, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Ends Start's program once Start is closed.
fn start_again() {
    let Some(id) = start() else { return };
    let until = Instant::now() + OPEN;
    while is_open() {
        if Instant::now() >= until {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    // SAFETY: the handle is closed by its owner.
    let ended = unsafe {
        OpenProcess(PROCESS_TERMINATE, false, id).and_then(|p| {
            let p = Handle(p);
            TerminateProcess(p.0, 0)
        })
    };
    if let Err(e) = ended {
        crate::log::error("Start keeps its old icons until the next sign-in", &e);
    }
}

/// Whether Start is open now.
fn is_open() -> bool {
    let _com = Com::new();
    // SAFETY: COM is there on this thread; the interface is let go before.
    unsafe {
        CoCreateInstance::<_, IAppVisibility>(&AppVisibility, None, CLSCTX_ALL)
            .and_then(|v| v.IsLauncherVisible())
            .is_ok_and(|v| v.as_bool())
    }
}

/// This session's Start: the program of that name in Windows' folder.
fn start() -> Option<u32> {
    let windows = PathBuf::from(std::env::var_os("SystemRoot")?);
    let session = |id: u32| {
        let mut s = 0;
        // SAFETY: `s` is a live out-param.
        unsafe { ProcessIdToSessionId(id, &mut s) }.ok().map(|()| s)
    };
    let ours = session(std::process::id())?;
    // SAFETY: the snapshot is closed by its owner; the entry says its size,
    // as Windows asks.
    unsafe {
        let all = Handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(all.0, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let id = entry.th32ProcessID;
            if String::from_utf16_lossy(&entry.szExeFile[..len]).eq_ignore_ascii_case(START)
                && session(id) == Some(ours)
                && program(id).is_some_and(|p| is_under(&p, &windows))
            {
                return Some(id);
            }
            more = Process32NextW(all.0, &mut entry).is_ok();
        }
    }
    None
}

/// The file of the process `id`.
fn program(id: u32) -> Option<PathBuf> {
    // SAFETY: the handle is closed by its owner; the buffer is as long as
    // it is said to be.
    unsafe {
        let process = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?);
        let mut name = vec![0u16; 32_768];
        let mut len = name.len() as u32;
        let buffer = PWSTR(name.as_mut_ptr());
        QueryFullProcessImageNameW(process.0, PROCESS_NAME_FORMAT(0), buffer, &mut len).ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &name[..len as usize],
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After the original icons came back, Windows' taskbar and Start's
    /// list went on showing the look's.
    #[test]
    fn a_shortcut_is_told_to_whoever_shows_it() {
        let folders = Folders {
            desktops: vec![(r"C:\U\Desktop".into(), false)],
            taskbar: Some(r"C:\U\Pinned\TaskBar".into()),
            starts: vec![(r"C:\U\Start Menu\Programs".into(), false)],
            ..Folders::default()
        };
        let who = |p: &str| told(&folders, &[r"D:\x.lnk".into(), p.into()]);
        let (none, all) = (
            Told::default(),
            Told {
                taskbar: true,
                start: true,
            },
        );
        assert_eq!(who(r"C:\U\Desktop\Notepad.lnk"), none);
        assert_eq!(who(r"C:\U\Start Menu\Programs of mine\A.lnk"), none);
        assert_eq!(who(r"c:\u\start menu\programs\Tools\A.lnk"), all);
        let pinned = who(r"C:\U\Pinned\TaskBar\Edge.lnk");
        assert!(pinned.taskbar && !pinned.start);
    }
}
