//! What the person chose, or what was chosen before; and the VANTA that is
//! on this PC already.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vanta_core::files::{File, Part, FILES};
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
use winreg::RegKey;

/// VANTA's own key, under HKLM for everyone, under HKCU for one person.
pub const KEY: &str = r"Software\VANTA";

/// The values in it.
pub const DIR: &str = "InstallDir";
pub const VERSION: &str = "Version";
/// Left by 0.1.0 too: the processor's driver was not wanted.
pub const NO_DRIVER: &str = "NoCpuDriver";
/// What a first start reads ([`vanta_core::settings`]).
pub const DRIVER: &str = "CpuDriver";
/// Parts that were not wanted: an update leaves them out too.
pub const NO_MICROPHONE: &str = "NoMicrophone";
pub const NO_CAPTURE: &str = "NoCapture";

/// What to put on the PC, and how.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub dir: PathBuf,
    /// For everyone on the PC, with one administrator prompt; or for the
    /// person who installs it, without what needs those rights.
    pub everyone: bool,
    pub desktop_shortcut: bool,
    pub start_with_windows: bool,
    /// PawnIO, for the processor's temperature and power.
    pub driver: bool,
    pub microphone: bool,
    pub capture: bool,
    /// VANTA's taskbar in place of Windows' from the first start on.
    pub taskbar: bool,
    /// The language picked in its window; "auto" when none was.
    pub language: String,
}

/// A VANTA that is on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub dir: PathBuf,
    pub everyone: bool,
    /// As it said when it was installed.
    pub version: String,
    pub driver: bool,
    pub microphone: bool,
    pub capture: bool,
}

/// The VANTA on this PC. There may be two, one of them of this person only:
/// the one in `dir`, else the one this program is of, else that for
/// everyone.
pub fn found(dir: Option<&Path>) -> Option<Found> {
    let here = std::env::current_exe().ok();
    let here = dir.or(here.as_deref().and_then(Path::parent));
    chosen([true, false].into_iter().filter_map(found_for), here)
}

/// The one in the folder `here`, else the first.
fn chosen(all: impl Iterator<Item = Found>, here: Option<&Path>) -> Option<Found> {
    let mut all: Vec<Found> = all.collect();
    all.sort_by_key(|f| !here.is_some_and(|h| same(h, &f.dir)));
    all.into_iter().next()
}

/// The VANTA for everyone on this PC, or this person's. One that lost its
/// program (an antivirus took it) is still there to be taken off, or made
/// whole again.
pub fn found_for(everyone: bool) -> Option<Found> {
    let hive = if everyone {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    };
    found_in_hive(&RegKey::predef(hive), everyone).filter(|f| f.dir.is_dir())
}

/// Whether two paths are the same folder's.
fn same(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| {
        p.to_string_lossy()
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    plain(a) == plain(b)
}

/// What `hive` says of a VANTA.
pub(crate) fn found_in_hive(hive: &RegKey, everyone: bool) -> Option<Found> {
    let key = hive
        .open_subkey_with_flags(KEY, KEY_READ | KEY_WOW64_64KEY)
        .ok()?;
    found_in(&key, everyone)
}

/// What `key` says of a VANTA.
pub(crate) fn found_in(key: &RegKey, everyone: bool) -> Option<Found> {
    let dir = PathBuf::from(key.get_value::<String, _>(DIR).ok()?);
    let not = |name: &str| key.get_value::<u32, _>(name).is_ok_and(|v| v == 1);
    safe_dir(&dir).then(|| Found {
        dir,
        everyone,
        version: key.get_value(VERSION).unwrap_or_default(),
        driver: everyone && !not(NO_DRIVER),
        microphone: everyone && !not(NO_MICROPHONE),
        capture: !not(NO_CAPTURE),
    })
}

impl Options {
    /// What the window starts from: as it was chosen before, or the
    /// defaults of a first install.
    pub fn first(found: Option<&Found>) -> Options {
        let language = vanta_core::settings::default_language();
        match found {
            Some(f) => Options {
                dir: f.dir.clone(),
                everyone: f.everyone,
                // 0.1.0 put it on everyone's desktop.
                desktop_shortcut: [crate::person::desktop_link(), crate::person::shared_link()]
                    .into_iter()
                    .flatten()
                    .any(|l| l.exists()),
                start_with_windows: crate::person::starts_with_windows(),
                driver: f.driver,
                microphone: f.microphone,
                capture: f.capture,
                // Its settings are there: the switch is in VANTA.
                taskbar: false,
                language,
            },
            None => Options {
                dir: free_dir(true),
                everyone: true,
                desktop_shortcut: true,
                start_with_windows: true,
                driver: false,
                microphone: true,
                capture: true,
                taskbar: false,
                language,
            },
        }
    }

    /// For everyone on the PC, or only for this person: the folder goes
    /// along.
    pub fn set_everyone(&mut self, everyone: bool) {
        if self.everyone != everyone {
            self.everyone = everyone;
            self.dir = free_dir(everyone);
        }
    }

    /// Whether `part` is put on the PC.
    pub fn wants(&self, part: Part) -> bool {
        match part {
            Part::Core => true,
            Part::Machine => self.everyone,
            Part::Capture => self.capture,
            Part::Microphone => self.everyone && self.microphone,
        }
    }

    /// The files to put there.
    pub fn files(&self) -> impl Iterator<Item = &'static File> + '_ {
        FILES.iter().filter(|f| self.wants(f.part))
    }
}

/// Where VANTA goes on Windows' own drive: Program Files, or the person's
/// programs.
pub fn default_dir(everyone: bool) -> PathBuf {
    let of = |name: &str, or: &str| {
        std::env::var_os(name).map_or_else(|| PathBuf::from(or), PathBuf::from)
    };
    if everyone {
        of("ProgramFiles", r"C:\Program Files").join("VANTA")
    } else {
        of("LOCALAPPDATA", r"C:\").join(r"Programs\VANTA")
    }
}

/// A folder VANTA may be put into: a full path on a drive, with a folder of
/// its own; never a drive's root or Windows' own folder.
pub fn safe_dir(dir: &Path) -> bool {
    let text = dir.to_string_lossy();
    let bytes = text.as_bytes();
    let on_drive =
        bytes.len() > 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    let own_folder = dir
        .components()
        .any(|c| matches!(c, std::path::Component::Normal(_)));
    let in_windows = std::env::var_os("SystemRoot").is_some_and(|w| {
        let windows = w.to_string_lossy().to_ascii_lowercase();
        let lower = text.to_ascii_lowercase();
        lower == windows || lower.starts_with(&format!(r"{windows}\"))
    });
    let plain = !text.contains("..") && !text.contains(['"', '<', '>', '|', '?', '*', '/']);
    on_drive && own_folder && !in_windows && plain
}

/// VANTA's usual folder, or where it can go when something else is there.
fn free_dir(everyone: bool) -> PathBuf {
    let usual = default_dir(everyone);
    if fit(&usual, None, everyone) {
        return usual;
    }
    let first = drives(everyone).into_iter().next();
    first.map_or(usual, |d| d.dir)
}

/// Whether `dir` can be VANTA's: it is not there yet, holds nothing or only
/// what a VANTA before left there, or is `ours`, where the VANTA Windows
/// knows of is. A link that leads somewhere else is not taken. For
/// `everyone` it is a folder nobody but an administrator can put another one
/// in the place of: in Program Files, or at a drive's root.
pub fn fit(dir: &Path, ours: Option<&Path>, everyone: bool) -> bool {
    let known = ours.is_some_and(|ours| same(ours, dir));
    let at_a_root = dir.parent().is_some_and(|above| above.parent().is_none());
    if everyone && !known && !at_a_root && !crate::rights::in_program_files(dir) {
        return false;
    }
    match dir.symlink_metadata() {
        Ok(m) if m.file_type().is_symlink() => return false,
        Ok(_) => {}
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    }
    if known {
        return true;
    }
    let Ok(inside) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut names = inside
        .flatten()
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .peekable();
    names.peek().is_none()
        || (names.all(|n| crate::places::is_left_over(&n))
            // Somebody else's folder with such a name in it is not VANTA's.
            && (!everyone || crate::rights::is_administrators(dir)))
}

/// A drive VANTA can go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    pub letter: char,
    /// Bytes.
    pub free: u64,
    /// VANTA's folder on it.
    pub dir: PathBuf,
}

/// The fixed drives VANTA can go to, Windows' own first. On another one it
/// is a folder at its root, which only administrators may change when it is
/// for everyone ([`crate::rights`]): a folder deeper in may lie in one that
/// anybody can rename.
pub fn drives(everyone: bool) -> Vec<Drive> {
    let home = default_dir(everyone);
    let own = home.to_string_lossy().chars().next().unwrap_or('C');
    let mut all: Vec<Drive> = vanta_health::drives::fixed_letters()
        .into_iter()
        .map(|letter| {
            let dir = if letter.eq_ignore_ascii_case(&own) {
                home.clone()
            } else {
                PathBuf::from(format!(r"{letter}:\VANTA"))
            };
            Drive {
                letter,
                free: free(letter).unwrap_or(0),
                dir,
            }
        })
        .filter(|d| fit(&d.dir, None, everyone))
        .collect();
    all.sort_by_key(|d| (!d.letter.eq_ignore_ascii_case(&own), d.letter));
    all
}

/// The room left on drive `letter`, bytes.
#[allow(unsafe_code)]
pub fn free(letter: char) -> Option<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut free = 0u64;
    // SAFETY: a NUL-terminated path and an out-parameter that outlive the
    // call.
    unsafe {
        GetDiskFreeSpaceExW(
            &HSTRING::from(format!(r"{letter}:\")),
            Some(&mut free),
            None,
            None,
        )
    }
    .ok()?;
    Some(free)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_of_its_own_is_installed_into() {
        assert!(safe_dir(Path::new(r"C:\Program Files\VANTA")));
        assert!(safe_dir(Path::new(r"D:\Apps\VANTA")));
        assert!(!safe_dir(Path::new(r"C:\")));
        assert!(!safe_dir(Path::new("VANTA")));
        assert!(!safe_dir(Path::new(r"\\server\share\VANTA")));
        assert!(!safe_dir(Path::new(r"C:\Program Files\..\Windows\x")));
        assert!(!safe_dir(Path::new("C:\\Apps\\a\"b")));
        if let Some(w) = std::env::var_os("SystemRoot") {
            let w = PathBuf::from(w);
            assert!(!safe_dir(&w));
            assert!(!safe_dir(&w.join("System32")));
            let beside = format!("{} old", w.display());
            assert!(safe_dir(Path::new(&beside)));
        }
    }

    #[test]
    fn a_vanta_for_one_person_leaves_out_what_needs_rights() {
        let mut o = Options::first(None);
        assert!(o.everyone && !o.driver && !o.taskbar);
        // Shown in Windows' language, it says so, not the one it was.
        for shown in ["ar", "en"] {
            vanta::i18n::set_language(shown);
            assert_eq!(Options::first(None).language, "auto", "{shown}");
        }
        let names = |o: &Options| o.files().map(|f| f.name).collect::<Vec<_>>();
        assert_eq!(names(&o).len(), FILES.len());
        o.set_everyone(false);
        assert!(o.dir.ends_with(r"Programs\VANTA"));
        let mine = names(&o);
        for name in [
            vanta_core::files::SERVICE,
            vanta_core::files::DRIVER,
            vanta_core::files::EFFECT,
        ] {
            assert!(!mine.contains(&name), "{name}");
        }
        assert!(mine.contains(&vanta_core::files::CAPTURE));
        o.capture = false;
        assert!(!names(&o).contains(&vanta_core::files::CAPTURE));
    }

    #[test]
    fn a_folder_with_something_else_in_it_is_not_taken() {
        let dir = std::env::temp_dir().join(format!("vanta-setup-free-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(fit(&dir, None, false));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(fit(&dir, None, false));
        // A theme of the person's, and a file that was open when VANTA went.
        std::fs::create_dir(dir.join("themes")).unwrap();
        std::fs::write(dir.join("vanta_apo.dll.12-3.old"), "x").unwrap();
        assert!(fit(&dir, None, false));
        std::fs::write(dir.join("vanta.exe"), "x").unwrap();
        assert!(!fit(&dir, None, false), "not one Windows knows of");
        assert!(fit(&dir, Some(&dir), false));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Anybody may rename a folder on another drive, and put one of their
    /// own there for the service to run from.
    #[test]
    fn for_everyone_no_folder_lies_in_one_that_anybody_can_change() {
        let fits = |dir: &str| fit(Path::new(dir), None, true);
        assert!(!fits(r"D:\Apps\No VANTA here"));
        assert!(fits(r"D:\No VANTA here"));
        assert!(fits(r"C:\Program Files\No VANTA here"));
        let deep = Path::new(r"D:\Apps\No VANTA here");
        assert!(fit(deep, Some(deep), true), "it is there already");
        assert!(fit(deep, None, false));
    }

    #[test]
    fn of_two_vantas_the_one_that_was_started_is_taken() {
        let one = |dir: &str, everyone| Found {
            dir: dir.into(),
            everyone,
            version: "0.2.0".into(),
            driver: false,
            microphone: false,
            capture: true,
        };
        let all = || {
            let mine = one(r"C:\Users\a\AppData\Local\Programs\VANTA", false);
            [one(r"C:\Program Files\VANTA", true), mine].into_iter()
        };
        let of = |here: Option<&str>| chosen(all(), here.map(Path::new)).unwrap().everyone;
        assert!(of(None));
        assert!(of(Some(r"D:\Downloads")));
        assert!(!of(Some(r"c:\users\A\AppData\Local\Programs\VANTA\")));
    }
}
