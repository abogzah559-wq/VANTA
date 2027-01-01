//! What of VANTA is the person's own rather than the PC's: its start with
//! Windows, the desktop shortcut, its settings. It is done with the
//! person's own rights, never by the account that said yes to Windows'
//! question.
//!
//! `#![allow(unsafe_code)]`: whose desktop this is has no safe wrapper.
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use vanta::discord::vault::{Credentials, Kept, Vault};
use vanta_core::files::PROGRAM;
use vanta_core::{paths, sign_in};
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

use crate::install::Note;
use crate::options::Options;
use crate::{keys, places, processes};

/// How long VANTA may take to quit when it is asked: it gives Windows back
/// what it holds and ends a recording.
const TO_QUIT: Duration = Duration::from_secs(20);

/// 0.1.0's entries in folders' menus, and what they ran.
const FOLDER_MENUS: [&str; 2] = [
    r"Software\Classes\Directory\shell",
    r"Software\Classes\Drive\shell",
];
const FOLDER_VERB: &str = "vanta";
const FOLDER_CLASS: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
/// 0.1.0's dock among what starts with Windows.
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const DOCK: &str = "VANTA Dock";

/// The shortcut on the person's desktop.
pub fn desktop_link() -> Option<PathBuf> {
    places::desktop(false).map(|d| d.join(places::LINK))
}

/// 0.1.0's shortcut, on everyone's desktop.
pub fn shared_link() -> Option<PathBuf> {
    places::desktop(true).map(|d| d.join(places::LINK))
}

/// Whether Windows starts VANTA for this person now. What cannot be read
/// (the Task Scheduler is busy, and asked a few times) is taken for yes, as
/// a first install has it: an update that turned it off would say nothing.
pub fn starts_with_windows() -> bool {
    for _ in 0..5 {
        if let Ok(on) = sign_in::starts() {
            return on;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    true
}

/// Whether this program runs as the person at the desktop: another
/// account may have answered Windows' question.
pub fn at_the_desktop() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    let mut id = 0u32;
    // SAFETY: plain queries with an out-parameter.
    unsafe {
        let shell = GetShellWindow();
        if shell.is_invalid() {
            // No desktop to ask: a remote command, which is the person's.
            return true;
        }
        GetWindowThreadProcessId(shell, Some(&mut id));
    }
    match (vanta::elevated::user_sid(), vanta::elevated::sid_of(id)) {
        (Some(here), Some(there)) => here == there,
        _ => true,
    }
}

/// Whether the VANTA in `dir` runs.
pub fn runs(dir: &Path) -> bool {
    processes::of(dir)
        .iter()
        .any(|(_, name)| name.eq_ignore_ascii_case(PROGRAM))
}

/// Asks the VANTA that runs to quit, and waits until it has; whether one
/// ran from `dir`. One that does not is ended later.
pub fn quit(dir: &Path) -> bool {
    let runs = || runs(dir);
    if !runs() {
        return false;
    }
    if vanta::single_instance::ask_to_quit() {
        let until = Instant::now() + TO_QUIT;
        while runs() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    true
}

/// After VANTA is on the PC: its start with Windows and the desktop
/// shortcut as chosen, and what 0.1.0 left in the person's part of Windows
/// gone.
pub fn settle(o: &Options) -> Vec<Note> {
    let mut notes = Vec::new();
    let app = o.dir.join(PROGRAM);
    if sign_in::set_for(&app, o.start_with_windows).is_err() {
        notes.push(Note::SignIn);
    }
    if let Some(link) = desktop_link() {
        if o.desktop_shortcut {
            if places::shortcut(&link, &app).is_err() {
                notes.push(Note::Desktop);
            }
        } else {
            let _ = std::fs::remove_file(&link);
        }
    }
    leftovers(&RegKey::predef(HKEY_CURRENT_USER));
    // A VANTA whose choice they are hands them over again when it opens.
    if !vanta::shell_mods::explorer_only(&vanta::shell_mods::load()).experimental {
        looks_off(paths::local_dir().as_deref());
    }
    notes
}

/// What the engine wrote down in Explorer, in `%TEMP%`.
const NOTES: [&str; 2] = ["vanta-shell.log", "vanta-tree.log"];

/// Windows' own programs as Windows draws them, and the engine's copies
/// they were given in `local` gone: 0.1.0 was ended in the middle of its
/// work.
fn looks_off(local: Option<&Path>) {
    if vanta::shell_mods::take_off() {
        // The engine hears it on a thread of its own.
        std::thread::sleep(Duration::from_millis(500));
    }
    if let Some(dir) = local {
        for copies in ["shell", "shell-open"] {
            clear(&dir.join(copies), None);
        }
    }
    for note in NOTES {
        let _ = std::fs::remove_file(std::env::temp_dir().join(note));
    }
    away_before(&std::env::temp_dir());
}

/// The engine's copies an earlier removal moved to `temp` ([`clear`])
/// gone, unless Explorer still has them open.
fn away_before(temp: &Path) {
    for inside in std::fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = inside.file_name();
        let mut parts = name.to_str().unwrap_or_default().splitn(4, '-');
        let number = |p: Option<&str>| p.is_some_and(|p| p.parse::<u32>().is_ok());
        let ours = parts.next() == Some("vanta")
            && number(parts.next())
            && number(parts.next())
            && parts
                .next()
                .is_some_and(|n| n.starts_with("vanta_shell-") && n.ends_with(".dll"));
        if ours {
            let _ = std::fs::remove_file(inside.path());
        }
    }
}

/// Takes 0.1.0's folder menus and its dock's start away. The menus' own
/// first entry is only VANTA's to change back when it is VANTA's.
fn leftovers(hive: &RegKey) {
    for menu in FOLDER_MENUS {
        let _ = keys::remove(hive, &format!(r"{menu}\{FOLDER_VERB}"));
        if let Ok(key) = hive.open_subkey_with_flags(menu, KEY_READ | KEY_WRITE) {
            if key
                .get_value::<String, _>("")
                .is_ok_and(|v| v == FOLDER_VERB)
            {
                let _ = key.delete_value("");
            }
        }
    }
    let _ = keys::remove(hive, FOLDER_CLASS);
    if let Ok(key) = hive.open_subkey_with_flags(RUN, KEY_WRITE) {
        let _ = key.delete_value(DOCK);
    }
}

/// VANTA leaves this person's Windows. Its settings stay when `keep`; the
/// pictures of the icons it changed stay while Windows still shows them, and
/// the record of what Windows had while some of it is not `back`: another
/// VANTA can finish that.
pub fn leave(app: &Path, keep: bool, back: PutBack) -> Vec<Note> {
    let mut notes = Vec::new();
    if sign_in::set_for(app, false).is_err() {
        notes.push(Note::SignIn);
    }
    if let Some(link) = desktop_link() {
        places::take(&link);
    }
    let hive = RegKey::predef(HKEY_CURRENT_USER);
    leftovers(&hive);
    looks_off(paths::local_dir().as_deref());
    let _ = keys::remove(
        &hive,
        &format!(r"Software\Classes\AppUserModelId\{}", paths::APP_ID),
    );
    let _ = keys::remove(&hive, crate::options::KEY);
    if let Some(dir) = paths::local_dir() {
        clear(&dir, (back != PutBack::All).then_some("icons"));
    }
    if back == PutBack::All {
        if let Some(dir) = shared_dir() {
            clear(&dir, None);
        }
    }
    if !keep {
        // What the island signed in to Discord with is in Windows'
        // Credential Manager, not in a folder.
        for what in [Kept::Tokens, Kept::Secret] {
            Credentials.forget(what);
        }
        if let Some(dir) = paths::data_dir() {
            clear(&dir, back.keeps());
        }
    }
    notes
}

/// How much of what VANTA changed in Windows is as it was before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PutBack {
    All,
    /// It was to be, and some of it would not.
    Partly,
    /// The person keeps it as it is.
    Kept,
}

impl PutBack {
    /// What stays in VANTA's own folder with its settings gone.
    fn keeps(self) -> Option<&'static str> {
        (self == PutBack::Partly).then_some(vanta_core::ledger::FILE)
    }
}

/// VANTA's folder every user can read: the clear picture that stands in for
/// the shortcuts' arrows.
fn shared_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|d| PathBuf::from(d).join("VANTA"))
}

/// Empties `dir` but for `but`, and takes it away when it is empty. A file
/// that is still open (Windows' Explorer keeps the taskbar engine until it
/// starts again) goes to where Windows throws away what is old.
fn clear(dir: &Path, but: Option<&str>) {
    /// Two folders may keep a file of the same name open.
    static AWAY: AtomicU32 = AtomicU32::new(0);
    for inside in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if but.is_some_and(|b| inside.file_name().eq_ignore_ascii_case(b)) {
            continue;
        }
        let path = inside.path();
        // A link's target is not VANTA's.
        let folder = path
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
        if folder {
            clear(&path, None);
        } else if std::fs::remove_file(&path).is_err() {
            let name = format!(
                "vanta-{}-{}-{}",
                std::process::id(),
                AWAY.fetch_add(1, Ordering::Relaxed),
                inside.file_name().to_string_lossy()
            );
            let away = std::env::temp_dir().join(name);
            if std::fs::rename(&path, &away).is_ok() {
                places::at_restart(&away);
            } else {
                // A link to a folder is taken away as one.
                let _ = std::fs::remove_dir(&path);
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vanta-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn earlier_menus_go_and_another_app_s_first_entry_stays() {
        let dir = place("menus");
        {
            let hive = keys::tests::private(&dir);
            for menu in FOLDER_MENUS {
                hive.create_subkey(format!(r"{menu}\vanta\command"))
                    .unwrap();
            }
            let directory = hive.create_subkey(FOLDER_MENUS[0]).unwrap().0;
            directory.set_value("", &"vanta").unwrap();
            let drive = hive.create_subkey(FOLDER_MENUS[1]).unwrap().0;
            drive.set_value("", &"another").unwrap();
            let run = hive.create_subkey(RUN).unwrap().0;
            run.set_value(DOCK, &"x").unwrap();
            run.set_value("Another", &"x").unwrap();
            leftovers(&hive);
            assert!(directory.get_value::<String, _>("").is_err());
            assert_eq!(drive.get_value::<String, _>("").unwrap(), "another");
            assert_eq!(drive.enum_keys().count() + directory.enum_keys().count(), 0);
            assert!(run.get_value::<String, _>(DOCK).is_err());
            assert!(run.get_value::<String, _>("Another").is_ok());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_is_emptied_but_for_what_windows_still_shows() {
        let dir = place("clear");
        let local = dir.join("VANTA");
        for f in [
            r"shell\vanta_shell-1-2.dll",
            r"icons\a.ico",
            r"iconify\x\y.json",
        ] {
            let f = local.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "x").unwrap();
        }
        clear(&local, Some("icons"));
        assert!(local.join(r"icons\a.ico").exists());
        assert_eq!(std::fs::read_dir(&local).unwrap().count(), 1);
        clear(&local, None);
        assert!(!local.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The Start menu's copy of the engine stayed on the PC: the taskbar's,
    /// of the same name and just as open, had been moved to its place.
    #[test]
    fn two_open_files_of_one_name_both_go() {
        let dir = place("two-open");
        let name = "vanta-two-open.exe";
        let local = dir.join("VANTA");
        let mut runs = Vec::new();
        for copies in ["shell", "shell-open"] {
            std::fs::create_dir_all(local.join(copies)).unwrap();
            runs.push(processes::tests::stand_in(&local.join(copies).join(name)));
        }
        clear(&local, None);
        assert!(!local.exists());
        for mut r in runs {
            let _ = r.kill();
            let _ = r.wait();
        }
        let mine = format!("vanta-{}-", std::process::id());
        for e in std::fs::read_dir(std::env::temp_dir()).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with(&mine) && n.ends_with(name) {
                std::fs::remove_file(e.path()).unwrap();
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 0.1.0's engine kept the taskbar black and without its clock after an
    /// upgrade: nobody told it to stop.
    #[test]
    fn windows_programs_get_their_own_look_back() {
        let dir = place("looks");
        for f in [
            r"shell\vanta_shell-1-2.dll",
            r"shell-open\x.rules",
            r"icons\a.ico",
        ] {
            let f = dir.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "x").unwrap();
        }
        vanta::shell_mods::record_handed();
        looks_off(Some(&dir));
        assert_eq!(vanta::shell_mods::handed(), [Default::default()]);
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["icons"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_an_earlier_removal_moved_away_goes() {
        let dir = place("before");
        for n in [
            "vanta-8688-0-vanta_shell-466944-1766.dll",
            "vanta-8688-1-vanta_shell-466944-1766.dll",
            "vanta-8688-1-theirs.dll",
            "vanta-x-1-vanta_shell-1-1.dll",
            "vanta_shell-466944-1766.dll",
        ] {
            std::fs::write(dir.join(n), "x").unwrap();
        }
        away_before(&dir);
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "vanta-8688-1-theirs.dll",
                "vanta-x-1-vanta_shell-1-1.dll",
                "vanta_shell-466944-1766.dll",
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn this_test_runs_as_the_person_at_the_desktop() {
        assert!(at_the_desktop());
    }
}
