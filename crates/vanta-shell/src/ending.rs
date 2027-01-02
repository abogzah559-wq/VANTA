//! Ends an app, as "End task" on Windows' taskbar does: its programs stop
//! at once, whether they answer or not, and ask nothing.
//!
//! What ends is the program that shows the app's windows, and what is the
//! same app beside it: the program that opened it and would only open it
//! again (Steam's windows are drawn by a program of its own; an updater's),
//! and what either started of itself. Not what an app opened for the user: a
//! game from its launcher, a program from a console.
//!
//! Never ended: this program, Windows' own shell (File Explorer's windows
//! are the desktop's and the taskbar's program), what hosts the windows of
//! every packaged app, and what Windows cannot go on without.

// `allow(unsafe_code)`: programs and windows are asked and ended through
// Win32, with no safe wrapper.
#![allow(unsafe_code)]

use std::collections::BTreeSet;

use windows::core::{s, w, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, FILETIME, HANDLE, HWND, WAIT_OBJECT_0,
};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessTimes, IsProcessCritical, OpenProcess, TerminateProcess,
    WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetShellWindow, GetWindowThreadProcessId, SW_HIDE,
};

use vanta_core::process_list::{ProcessReader, RawProcess};

use crate::{grouping, tracker};

/// A running program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub pid: u32,
    /// The program that started it; it may be gone, and its number another's.
    parent: u32,
    /// When it started, 100 ns.
    started: i64,
    /// Its file, as [`tracker::normalize_id`] writes it.
    file: String,
}

/// What hosts the windows of every packaged app.
const FRAME_HOST: &str = "applicationframehost.exe";

/// Whether ending the app with `windows` is offered: there is a program of
/// it that may be ended.
#[must_use]
pub fn can_end(windows: &[isize]) -> bool {
    let (ours, shell) = (own(), shells());
    windows
        .iter()
        .map(|&w| owner(behind_ghost(HWND(w as *mut _))))
        .any(|pid| pid != 0 && pid != ours && Some(pid) != shell)
}

/// The file of the program that shows `window`.
#[must_use]
pub fn program_of(window: isize) -> Option<String> {
    let running = ProcessReader::default().read().unwrap_or_default();
    let shown = shown_by(HWND(window as *mut _), &running);
    tracker::program_of(*shown.first()?)
}

/// The programs of the app with `windows` (see the module), the ones that
/// open others first. One look at everything that runs: off the UI thread.
#[must_use]
pub fn of(windows: &[isize]) -> Vec<Program> {
    let running = ProcessReader::default().read().unwrap_or_default();
    let shown: Vec<u32> = windows
        .iter()
        .flat_map(|&w| shown_by(HWND(w as *mut _), &running))
        .collect();
    let mut others: Vec<u32> = tracker::WindowTracker::default()
        .list_with_workspaces(true)
        .iter()
        .filter(|w| !windows.contains(&w.hwnd))
        .map(|w| owner(behind_ghost(HWND(w.hwnd as *mut _))))
        .filter(|pid| !shown.contains(pid))
        .collect();
    others.push(own());
    others.extend(shells());
    let running: Vec<Program> = running
        .iter()
        .map(|p| Program {
            pid: p.pid,
            parent: p.parent,
            started: p.create_time,
            // Its whole path is asked only for what may be part of the app.
            file: p.name.to_lowercase(),
        })
        .collect();
    let mut found = together(&shown, &others, &running, |p| {
        tracker::program_of(p.pid).map_or_else(|| p.file.clone(), |f| tracker::normalize_id(&f))
    });
    found.retain(|p| !p.file.ends_with(FRAME_HOST) && !is_critical(p.pid));
    found
}

/// Of `running`, the programs of the app whose windows `shown` show, without
/// `others`: what has windows of another app, and what never ends. `file`
/// finds a program's file.
fn together(
    shown: &[u32],
    others: &[u32],
    running: &[Program],
    file: impl Fn(&Program) -> String,
) -> Vec<Program> {
    let named = |p: &Program| Program {
        file: file(p),
        ..p.clone()
    };
    let mut found: Vec<Program> = running
        .iter()
        .filter(|p| shown.contains(&p.pid) && !others.contains(&p.pid))
        .map(named)
        .collect();
    let mut seen: BTreeSet<u32> = found.iter().map(|p| p.pid).collect();
    seen.extend(others);
    // Up: what opened them, while it is the same app.
    let mut at = 0;
    while at < found.len() {
        let child = found[at].clone();
        at += 1;
        let parent = running
            .iter()
            .find(|p| p.pid == child.parent && p.started <= child.started);
        let Some(parent) = parent.filter(|p| !seen.contains(&p.pid)).map(named) else {
            continue;
        };
        if parent.file == child.file || grouping::starts(&parent.file, &child.file) {
            seen.insert(parent.pid);
            found.push(parent);
        }
    }
    // First what would open the others again.
    found.reverse();
    // Down: what they started of the same app.
    let mut at = 0;
    while at < found.len() {
        let parent = found[at].clone();
        at += 1;
        for child in running
            .iter()
            .filter(|p| p.parent == parent.pid && p.started >= parent.started)
        {
            if seen.contains(&child.pid) {
                continue;
            }
            let child = named(child);
            if beside(&parent.file, &child.file) || grouping::starts(&parent.file, &child.file) {
                seen.insert(child.pid);
                found.push(child);
            }
        }
    }
    found
}

/// Whether two programs' files stand in one folder.
fn beside(a: &str, b: &str) -> bool {
    let folder = |p: &str| p.rsplit_once('\\').map(|(folder, _)| folder.to_owned());
    folder(a).is_some() && folder(a) == folder(b)
}

/// Ends `programs`, and waits until they have gone. Those that are still
/// there: this user may not end them, a program an administrator started
/// ([`end_as_administrator`]).
///
/// What they had unsaved is lost. Off the UI thread.
#[must_use]
pub fn end(programs: &[Program]) -> Vec<Program> {
    /// How long one may take to go: what it still writes to a disk.
    const GOES: u32 = 3000;
    // All are held before the first ends: none's number becomes another's.
    let held: Vec<(Option<HANDLE>, &Program)> = programs
        .iter()
        .filter(|p| is_running(p))
        .map(|p| {
            let access = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
            // SAFETY: closed below.
            (unsafe { OpenProcess(access, false, p.pid) }.ok(), p)
        })
        .collect();
    for (handle, _) in &held {
        if let Some(handle) = *handle {
            // SAFETY: the handle is ours, with that right.
            let _ = unsafe { TerminateProcess(handle, 1) };
        }
    }
    let mut left = Vec::new();
    for (handle, program) in held {
        // SAFETY: as above; closed once.
        let went = handle.is_some_and(|handle| unsafe {
            let went = WaitForSingleObject(handle, GOES) == WAIT_OBJECT_0;
            let _ = CloseHandle(handle);
            went
        });
        if !went && is_running(program) {
            left.push(program.clone());
        }
    }
    left
}

/// Ends `programs` as an administrator, whom Windows asks first; and then
/// those that are still there. None when the user said no.
///
/// # Errors
/// When Windows could not ask.
pub fn end_as_administrator(programs: &[Program]) -> windows::core::Result<Option<Vec<Program>>> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let file = HSTRING::from(format!(r"{root}\System32\taskkill.exe"));
    let arguments = HSTRING::from(taskkill(programs));
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call; the process handle it gives is
    // closed once.
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut request) {
            return if e.code() == ERROR_CANCELLED.to_hresult() {
                Ok(None)
            } else {
                Err(e)
            };
        }
        if !request.hProcess.is_invalid() {
            WaitForSingleObject(request.hProcess, 30_000);
            let _ = CloseHandle(request.hProcess);
        }
    }
    Ok(Some(
        programs.iter().filter(|p| is_running(p)).cloned().collect(),
    ))
}

/// What Windows' `taskkill` is told.
fn taskkill(programs: &[Program]) -> String {
    programs
        .iter()
        .fold("/F".to_owned(), |all, p| format!("{all} /PID {}", p.pid))
}

/// Whether `program` still runs: its number may be another's by now.
fn is_running(program: &Program) -> bool {
    // SAFETY: plain queries; the handle is closed once.
    unsafe {
        let Ok(handle) = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            program.pid,
        ) else {
            // There, and closed to this user; or gone.
            return tracker::program_of(program.pid)
                .is_some_and(|f| tracker::normalize_id(&f) == program.file);
        };
        let mut times = [FILETIME::default(); 4];
        let [started, ended, kernel, user] = &mut times;
        let known = GetProcessTimes(handle, started, ended, kernel, user).is_ok();
        let over = WaitForSingleObject(handle, 0) == WAIT_OBJECT_0;
        let _ = CloseHandle(handle);
        let started =
            (i64::from(times[0].dwHighDateTime) << 32) | i64::from(times[0].dwLowDateTime);
        !over && (!known || started == program.started)
    }
}

/// Whether Windows stops when this one ends.
fn is_critical(pid: u32) -> bool {
    // SAFETY: a plain query; the handle is closed once.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut critical = BOOL(0);
        let asked = IsProcessCritical(handle, &mut critical);
        let _ = CloseHandle(handle);
        asked.is_ok() && critical.as_bool()
    }
}

fn own() -> u32 {
    // SAFETY: a plain query.
    unsafe { GetCurrentProcessId() }
}

/// The program that is Windows' desktop and taskbar.
fn shells() -> Option<u32> {
    // SAFETY: plain queries.
    unsafe {
        let desktop = GetShellWindow();
        (!desktop.is_invalid())
            .then(|| owner(desktop))
            .filter(|pid| *pid != 0)
    }
}

fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: a plain query; `pid` stays 0 for a window that is gone.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

/// The programs of `running` that show `window`: a packaged app's are those
/// that run as it, since the frame around its contents is Windows' own; a
/// window that does not answer shows as one of Windows' in its place.
fn shown_by(window: HWND, running: &[RawProcess]) -> Vec<u32> {
    let window = behind_ghost(window);
    let pid = owner(window);
    let frame = running
        .iter()
        .any(|p| p.pid == pid && p.name.eq_ignore_ascii_case(FRAME_HOST));
    if !frame {
        return (pid != 0).then_some(pid).into_iter().collect();
    }
    // SAFETY: a plain query of the window's children. Its contents are not
    // in it while it is minimised.
    let inside =
        unsafe { FindWindowExW(Some(window), None, w!("Windows.UI.Core.CoreWindow"), None) };
    let inside = inside.map_or(0, owner);
    let app = tracker::window_aumid(window);
    let runs = |pid| {
        app.as_deref()
            .zip(runs_as(pid).as_deref())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    };
    running
        .iter()
        .map(|p| p.pid)
        .filter(|&pid| pid != 0 && (pid == inside || runs(pid)))
        .collect()
}

/// The packaged app that the program `pid` runs as.
fn runs_as(pid: u32) -> Option<String> {
    let mut name = [0u16; 512];
    // SAFETY: the buffer has the length given; the handle is closed once.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut len = name.len() as u32;
        let asked = GetApplicationUserModelId(process, &mut len, Some(PWSTR(name.as_mut_ptr())));
        let _ = CloseHandle(process);
        // The length counts the NUL at its end.
        asked
            .is_ok()
            .then(|| String::from_utf16_lossy(&name[..len.saturating_sub(1) as usize]))
    }
}

/// The window that does not answer which `window` stands in for, or
/// `window` itself.
fn behind_ghost(window: HWND) -> HWND {
    type Behind = unsafe extern "system" fn(HWND) -> HWND;
    let mut class = [0u16; 16];
    // SAFETY: the buffer has that length. The function is user32's, loaded
    // in every program with windows, and takes and gives a window.
    unsafe {
        let len = GetClassNameW(window, &mut class).max(0) as usize;
        if String::from_utf16_lossy(&class[..len]) != "Ghost" {
            return window;
        }
        let found = GetModuleHandleW(w!("user32.dll"))
            .ok()
            .and_then(|user| GetProcAddress(user, s!("HungWindowFromGhostWindow")));
        let Some(found) = found else {
            return window;
        };
        let behind: Behind = std::mem::transmute(found);
        let hung = behind(window);
        if hung.is_invalid() {
            window
        } else {
            hung
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(pid: u32, parent: u32, started: i64, file: &str) -> Program {
        Program {
            pid,
            parent,
            started,
            file: file.to_owned(),
        }
    }

    fn of_these(shown: &[u32], others: &[u32], running: &[Program]) -> Vec<u32> {
        together(shown, others, running, |p| p.file.clone())
            .iter()
            .map(|p| p.pid)
            .collect()
    }

    /// Steam draws its windows in a program of its own and starts it again
    /// when it ends: Steam ends first, and the game it opened goes on.
    #[test]
    fn steam_ends_whole_and_its_game_goes_on() {
        const STEAM: &str = r"c:\program files (x86)\steam";
        let helper = format!(r"{STEAM}\bin\cef\cef.win7x64\steamwebhelper.exe");
        let running = [
            program(4, 0, 1, r"c:\windows\explorer.exe"),
            program(10, 4, 5, &format!(r"{STEAM}\steam.exe")),
            program(11, 10, 6, &helper),
            program(12, 11, 7, &helper),
            program(
                13,
                10,
                8,
                &format!(r"{STEAM}\steamapps\common\game\game.exe"),
            ),
        ];
        assert_eq!(of_these(&[11], &[13], &running), [10, 11, 12]);
        // Also before the game has a window.
        assert_eq!(of_these(&[11], &[], &running), [10, 11, 12]);
        assert_eq!(of_these(&[13], &[11], &running), [13]);
    }

    /// A browser's other programs go with it; what it opened does not, nor
    /// a program whose number its starter's has become.
    #[test]
    fn what_an_app_started_of_itself_goes_with_it() {
        let browser = r"c:\program files\browser\browser.exe";
        let running = [
            program(20, 4, 10, browser),
            program(21, 20, 11, browser),
            program(22, 20, 12, r"c:\program files\browser\crash.exe"),
            program(23, 20, 13, r"c:\users\x\downloads\setup.exe"),
            program(24, 20, 9, browser),
            program(25, 23, 14, browser),
        ];
        assert_eq!(of_these(&[20], &[], &running), [20, 21, 22]);
        // Explorer, started by the one that is the desktop: that one and
        // what it opened stay.
        let explorer = r"c:\windows\explorer.exe";
        let windows = [
            program(1, 0, 1, explorer),
            program(2, 1, 2, explorer),
            program(3, 1, 3, r"c:\windows\regedit.exe"),
        ];
        assert_eq!(of_these(&[2], &[1], &windows), [2]);
        assert_eq!(of_these(&[1], &[1], &windows), [0u32; 0]);
        // Another app's window keeps its program, in the same folder too.
        assert_eq!(of_these(&[20], &[22], &running), [20, 21]);
        assert_eq!(of_these(&[99], &[], &running), [0u32; 0]);
    }

    /// Two windows of two programs of one app, each found once.
    #[test]
    fn each_program_ends_once() {
        let app = r"c:\app\app.exe";
        let running = [program(30, 1, 5, app), program(31, 30, 6, app)];
        let found = of_these(&[30, 31], &[], &running);
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn an_administrator_is_told_each_number() {
        let two = [program(7, 0, 0, ""), program(4711, 0, 0, "")];
        assert_eq!(taskkill(&two), "/F /PID 7 /PID 4711");
    }

    /// A program of the test's own: it ends, and is known to be gone; one
    /// whose number is the same but that started at another time is another.
    #[test]
    fn a_program_ends_and_is_gone() {
        let root = std::env::var("SystemRoot").unwrap();
        // Waits for what never comes.
        let mut child = std::process::Command::new(format!(r"{root}\System32\cmd.exe"))
            .args(["/d", "/q"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let all = ProcessReader::default().read().unwrap();
        let it = all.iter().find(|p| p.pid == child.id()).unwrap();
        let it = program(
            it.pid,
            it.parent,
            it.create_time,
            &format!(r"{}\system32\cmd.exe", root.to_lowercase()),
        );
        let other = Program {
            started: it.started - 1,
            ..it.clone()
        };
        assert!(is_running(&it) && !is_running(&other));
        assert_eq!(end(&[other]), []);
        assert!(child.try_wait().unwrap().is_none());
        assert_eq!(end(std::slice::from_ref(&it)), []);
        assert_eq!(child.wait().unwrap().code(), Some(1));
        assert!(!is_running(&it));
    }

    /// This program is never what ends.
    #[test]
    fn this_program_is_left_alone() {
        let desktop = shells();
        assert_ne!(desktop, Some(own()));
        // SAFETY: a plain query.
        let shell = unsafe { GetShellWindow() };
        if !shell.is_invalid() {
            assert!(!can_end(&[shell.0 as isize]));
            assert_eq!(of(&[shell.0 as isize]), []);
        }
        assert!(!can_end(&[]));
    }
}
