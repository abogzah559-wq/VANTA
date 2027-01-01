//! Files on the drive: put there so that the ones before them can come
//! back, taken away while a program still has them open, and shortcuts.
//!
//! `#![allow(unsafe_code)]`: Windows' own folders, shortcuts and what it
//! does at its next start have no safe wrapper.
#![allow(unsafe_code)]

use std::io;
use std::path::{Path, PathBuf};

use windows::core::{Interface, GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_PublicDesktop,
    IShellLinkW, SHGetKnownFolderPath, ShellLink, KNOWN_FOLDER_FLAG,
};

use crate::journal::{Back, Journal};

/// The shortcut's name.
pub const LINK: &str = "VANTA.lnk";

fn known(id: &GUID) -> Option<PathBuf> {
    // SAFETY: a live identifier; the text is copied, then freed once.
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let path = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0.cast()));
        path
    }
}

/// The Start menu's list of apps: everyone's, or this person's.
pub fn start_menu(everyone: bool) -> Option<PathBuf> {
    known(if everyone {
        &FOLDERID_CommonPrograms
    } else {
        &FOLDERID_Programs
    })
}

/// The desktop: this person's, or everyone's (where 0.1.0 put its
/// shortcut).
pub fn desktop(everyone: bool) -> Option<PathBuf> {
    known(if everyone {
        &FOLDERID_PublicDesktop
    } else {
        &FOLDERID_Desktop
    })
}

/// A name beside `file` that nothing has.
fn aside(file: &Path) -> PathBuf {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let mut number = 0;
    loop {
        let free = file.with_file_name(format!("{name}.{}-{number}.old", std::process::id()));
        if !free.exists() {
            return free;
        }
        number += 1;
    }
}

/// Whether `name` is of what stays in VANTA's folder after it was taken off:
/// the person's own themes, and what was still open.
pub fn is_left_over(name: &str) -> bool {
    name.eq_ignore_ascii_case(vanta_core::files::THEMES)
        || is_aside(name)
        || (name.starts_with(PARKED) && name.ends_with(".exe"))
}

/// Whether `name` is one [`aside`] gave (an earlier update's, still open
/// then).
fn is_aside(name: &str) -> bool {
    name.strip_suffix(".old")
        .and_then(|n| n.rsplit_once('.'))
        .and_then(|(_, n)| n.split_once('-'))
        .is_some_and(|(a, b)| {
            [a, b]
                .iter()
                .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Takes `path`, a file or a folder, out of the way: kept beside its place
/// until everything went well. A program that has a file open goes on with
/// it: an open program can be renamed, not replaced. Fine when nothing is
/// there.
pub fn set_aside(path: &Path, journal: &mut Journal) -> Result<(), String> {
    let old = aside(path);
    match std::fs::rename(path, &old) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(said(path, &e)),
        Ok(()) => {}
    }
    let (from, to) = (old.clone(), path.to_owned());
    journal.done(Back::Files, move || {
        std::fs::rename(&from, &to).map_err(|e| said(&to, &e))
    });
    journal.after(move || take(&old));
    Ok(())
}

/// Moves the file `new`, written whole beside `path`, into its place.
pub fn put(new: &Path, path: &Path, journal: &mut Journal) -> Result<(), String> {
    set_aside(path, journal)?;
    std::fs::rename(new, path).map_err(|e| said(path, &e))?;
    let path = path.to_owned();
    journal.done(Back::Files, move || {
        std::fs::remove_file(&path).map_err(|e| said(&path, &e))
    });
    Ok(())
}

/// Makes the folder `dir` and those above it that are not there.
pub fn make_dir(dir: &Path, journal: &mut Journal) -> Result<(), String> {
    if dir.is_dir() {
        return Ok(());
    }
    if let Some(above) = dir.parent() {
        make_dir(above, journal)?;
    }
    std::fs::create_dir(dir).map_err(|e| said(dir, &e))?;
    made_dir(dir, journal);
    Ok(())
}

/// The folder `dir` was made: it goes when it is empty again.
pub fn made_dir(dir: &Path, journal: &mut Journal) {
    let dir = dir.to_owned();
    journal.done(Back::Files, move || {
        std::fs::remove_dir(&dir).map_err(|e| said(&dir, &e))
    });
}

/// What is said of a file that another program has open, after its name.
pub const IN_USE: &str = ": is open in another program";

/// Windows' numbers for that.
const OPEN_ELSEWHERE: [u32; 2] = [ERROR_SHARING_VIOLATION.0, ERROR_LOCK_VIOLATION.0];

fn said(path: &Path, e: &io::Error) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let code = e.raw_os_error().map(i32::cast_unsigned);
    if code.is_some_and(|c| OPEN_ELSEWHERE.contains(&c)) {
        return format!("{name}{IN_USE}");
    }
    format!("{name}: {e}")
}

/// The installed uninstaller's name while it waits to be deleted.
const PARKED: &str = "vanta-uninstall-";

/// Takes `path` away now, or, still open somewhere, when Windows next
/// starts.
pub fn take(path: &Path) {
    let gone = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    if gone.is_err_and(|e| e.kind() != io::ErrorKind::NotFound) {
        // Under another name: a VANTA that is back by then keeps its own.
        let away = aside(path);
        match std::fs::rename(path, &away) {
            Ok(()) => at_restart(&away),
            Err(_) => at_restart(path),
        }
    }
}

/// `path` goes when Windows next starts. Only an administrator may ask for
/// that; without the right it goes when this person next signs in.
pub fn at_restart(path: &Path) {
    // SAFETY: a NUL-terminated path that outlives the call; no new name
    // means "delete".
    let asked = unsafe {
        MoveFileExW(
            &HSTRING::from(path.as_os_str()),
            PCWSTR::null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        )
    };
    if asked.is_err() {
        at_sign_in(path);
    }
}

/// The name and the command of `path`'s deletion among what runs once: a
/// folder goes only when it is empty.
fn deletion(path: &Path) -> (String, String) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let how = if path.is_dir() { "rd" } else { "del /q" };
    (
        format!("VANTA {name}"),
        format!("cmd.exe /d /q /c {how} \"{}\"", path.display()),
    )
}

#[cfg(not(test))]
fn at_sign_in(path: &Path) {
    let hive = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let (name, command) = deletion(path);
    if let Err(e) = crate::keys::run_once(&hive, &name, &command) {
        crate::note("a file that goes later", &e);
    }
}

/// Tests change nothing of this PC's.
#[cfg(test)]
fn at_sign_in(path: &Path) {
    let _ = deletion(path);
}

/// Where Windows throws away what is old: its own folder for an
/// administrator, else the person's. In Windows' own anyone may put a file,
/// but only an administrator's command finds it there again to delete it.
fn throw_away(rights: bool) -> Vec<PathBuf> {
    let windows = std::env::var_os("SystemRoot")
        .filter(|_| rights)
        .map(|w| PathBuf::from(w).join("Temp"));
    windows.into_iter().chain([std::env::temp_dir()]).collect()
}

/// Takes VANTA's own files out of `dir`, and the folder when nothing else
/// is in it. This program, when it runs from there, goes too: it is moved
/// to where Windows keeps what it may throw away, and deleted at its next
/// start.
pub fn empty(dir: &Path) {
    use vanta_core::files::{FILES, GONE, THEMES, UNINSTALLER};
    for name in FILES.iter().map(|f| f.name).chain(GONE.iter().copied()) {
        let path = dir.join(name);
        if path.symlink_metadata().is_ok() {
            take(&path);
        }
    }
    let inside = std::fs::read_dir(dir).into_iter().flatten().flatten();
    for left in inside {
        if is_aside(&left.file_name().to_string_lossy()) {
            take(&left.path());
        }
    }
    // Only when empty: a theme or a file the person put there stays.
    let _ = std::fs::remove_dir(dir.join(THEMES));
    let uninstaller = dir.join(UNINSTALLER);
    if std::fs::remove_file(&uninstaller).is_err() && uninstaller.exists() {
        let name = format!("{PARKED}{}.exe", std::process::id());
        let away = throw_away(vanta::elevation::is_elevated())
            .into_iter()
            .chain([dir.to_owned()])
            .map(|d| d.join(&name))
            .find(|to| std::fs::rename(&uninstaller, to).is_ok());
        at_restart(&away.unwrap_or(uninstaller));
    }
    if std::fs::remove_dir(dir).is_err_and(|e| e.kind() != io::ErrorKind::NotFound) {
        // Something is still open in it: Windows takes the folder at its
        // next start, only when it is empty then.
        at_restart(dir);
    }
}

/// COM on this thread while it lives.
struct Com(bool);

impl Com {
    fn start() -> Com {
        // SAFETY: matched below on this thread when it succeeded.
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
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

/// Writes the shortcut `link` to the program `to`.
pub fn shortcut(link: &Path, to: &Path) -> Result<(), String> {
    write_link(link, to).map_err(|e| said(link, &e.into()))
}

fn write_link(link: &Path, to: &Path) -> windows::core::Result<()> {
    let _com = Com::start();
    // SAFETY: COM runs on this thread; every text is NUL-terminated and
    // outlives its call.
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(to.as_os_str()))?;
        if let Some(dir) = to.parent() {
            shell.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        shell
            .cast::<IPersistFile>()?
            .Save(&HSTRING::from(link.as_os_str()), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::STGM_READ;

    fn place(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vanta-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut all: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        all.sort();
        all
    }

    /// Without an administrator's rights the uninstaller's own file stayed
    /// in the temporary folder.
    #[test]
    fn what_is_still_open_is_deleted_at_the_next_sign_in() {
        let dir = place("once");
        let file = dir.join("vanta-uninstall-7.exe");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(
            deletion(&file),
            (
                "VANTA vanta-uninstall-7.exe".to_owned(),
                format!("cmd.exe /d /q /c del /q \"{}\"", file.display())
            )
        );
        assert_eq!(
            deletion(&dir).1,
            format!("cmd.exe /d /q /c rd \"{}\"", dir.display())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_rights_nothing_goes_to_windows_own_folder() {
        assert_eq!(throw_away(false), [std::env::temp_dir()]);
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("Temp");
        assert_eq!(throw_away(true), [windows, std::env::temp_dir()]);
    }

    #[test]
    fn a_file_somebody_has_open_is_said_to_be() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = place("held");
        let file = dir.join("a.exe");
        std::fs::write(&file, "x").unwrap();
        let alone = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        let said = set_aside(&file, &mut Journal::default());
        assert_eq!(said, Err(format!("a.exe{IN_USE}")));
        drop(alone);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_in_its_new_place_can_be_taken_back() {
        let dir = place("put");
        let at = |n: &str| dir.join(n);
        std::fs::write(at("a.exe"), "old").unwrap();
        for (n, what) in [("a.exe.new", "new"), ("b.exe.new", "b")] {
            std::fs::write(at(n), what).unwrap();
        }
        let mut j = Journal::default();
        put(&at("a.exe.new"), &at("a.exe"), &mut j).unwrap();
        put(&at("b.exe.new"), &at("b.exe"), &mut j).unwrap();
        make_dir(&dir.join("x/y"), &mut j).unwrap();
        assert_eq!(std::fs::read(at("a.exe")).unwrap(), b"new");
        let taken = j.take_back();
        assert_eq!((taken.back, taken.left), (vec![Back::Files], vec![]));
        assert_eq!(names(&dir), ["a.exe"]);
        assert_eq!(std::fs::read(at("a.exe")).unwrap(), b"old");

        std::fs::write(at("a.exe.new"), "new").unwrap();
        let mut j = Journal::default();
        put(&at("a.exe.new"), &at("a.exe"), &mut j).unwrap();
        j.keep();
        assert_eq!(names(&dir), ["a.exe"], "nothing of the old one is left");
        assert_eq!(std::fs::read(at("a.exe")).unwrap(), b"new");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_running_program_is_replaced() {
        let dir = place("open");
        let exe = dir.join("vanta.exe");
        let mut runs = crate::processes::tests::stand_in(&exe);
        let new = dir.join("vanta.exe.new");
        std::fs::write(&new, "new").unwrap();
        let mut j = Journal::default();
        let done = put(&new, &exe, &mut j);
        let _ = runs.kill();
        let _ = runs.wait();
        done.unwrap();
        j.keep();
        assert_eq!(names(&dir), ["vanta.exe"]);
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_vanta_s_own_files_are_taken_out() {
        let dir = place("empty");
        std::fs::create_dir_all(dir.join("themes")).unwrap();
        for f in vanta_core::files::FILES {
            std::fs::write(dir.join(f.name), "x").unwrap();
        }
        std::fs::write(dir.join(r"themes\ember.vantatheme"), "of 0.2.4").unwrap();
        let old = aside(&dir.join("vanta_shell.dll"));
        std::fs::write(&old, "x").unwrap();
        std::fs::write(dir.join("uninstall.exe"), "x").unwrap();
        std::fs::write(dir.join("mine.old"), "mine").unwrap();
        std::fs::write(dir.join(r"themes\mine.vantatheme"), "mine").unwrap();
        empty(&dir);
        assert_eq!(names(&dir), ["mine.old", "themes"]);
        assert_eq!(names(&dir.join("themes")), ["mine.vantatheme"]);
        std::fs::remove_file(dir.join("mine.old")).unwrap();
        std::fs::remove_dir_all(dir.join("themes")).unwrap();
        empty(&dir);
        assert!(!dir.exists());
    }

    #[test]
    fn a_name_put_aside_is_known_again() {
        assert!(is_aside("vanta.exe.4312-0.old"));
        for other in ["notes.old", "a.b.old", "vanta.exe", "x.12.old", "x.-.old"] {
            assert!(!is_aside(other), "{other}");
        }
    }

    /// Where the shortcut `link` leads, as Windows reads it.
    fn leads_to(link: &Path) -> PathBuf {
        let _com = Com::start();
        let mut path = [0u16; 512];
        // SAFETY: COM runs on this thread; the text and the room for the
        // path outlive their calls.
        unsafe {
            let shell: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let file: IPersistFile = shell.cast().unwrap();
            file.Load(&HSTRING::from(link.as_os_str()), STGM_READ)
                .unwrap();
            shell.GetPath(&mut path, std::ptr::null_mut(), 0).unwrap();
        }
        let end = path.iter().position(|c| *c == 0).unwrap();
        PathBuf::from(String::from_utf16_lossy(&path[..end]))
    }

    #[test]
    fn a_shortcut_leads_to_its_program() {
        let dir = place("link");
        let to = dir.join("vanta.exe");
        std::fs::write(&to, "x").unwrap();
        let link = dir.join(LINK);
        shortcut(&link, &to).unwrap();
        // Windows may write a folder's name in full where `to` has its
        // short one (`RUNNER~1`): the same file is what counts.
        assert_eq!(
            leads_to(&link).canonicalize().unwrap(),
            to.canonicalize().unwrap()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
