//! Cleanup (`07` P7): what Windows and the apps leave behind that can go,
//! how much of it there is, and taking it away.
//!
//! Nothing is deleted outside the places [`spots`] lists, each a folder
//! Windows names (the known folders, never a path typed or read from a
//! setting), and nothing is followed out of them: a link inside a place
//! is removed itself, never what it points at; a place that is itself a
//! link, a drive's root, or holds Windows, the programs' data or the
//! profile is left alone. The places and their rules are Windows' own
//! Disk Cleanup's (its handlers under `HKLM\SOFTWARE\Microsoft\Windows\
//! CurrentVersion\Explorer\VolumeCaches`): temporary files untouched for a
//! week, error reports, memory dumps, the thumbnails' databases.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// One row of the Cleanup card: something that can be cleaned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum What {
    /// The person's temporary files (untouched for a week).
    Temp,
    /// Windows' own temporary files (untouched for a week); only an
    /// administrator may see or delete them.
    WindowsTemp,
    /// What Windows Update downloaded and has installed.
    UpdateCache,
    /// Delivery Optimisation's copies of updates (Windows' own cmdlets).
    DeliveryOptimisation,
    /// Explorer's thumbnails, made again when a folder is opened.
    Thumbnails,
    /// Programs' and Windows' crash dumps and error reports.
    CrashDumps,
    /// The graphics drivers' compiled shaders, made again by games.
    ShaderCaches,
    /// A browser's cache: each one only when the person ticks it.
    Browser(Browser),
    /// What VANTA's replay left on the drive.
    Replay,
    /// The Recycle Bin, on every drive.
    RecycleBin,
    /// Downloads untouched for a number of days (off until ticked).
    Downloads,
    /// The Windows installation an upgrade kept (`C:\Windows.old`).
    WindowsOld,
}

/// The browsers whose caches are known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Browser {
    Edge,
    Chrome,
    Brave,
    Firefox,
}

impl Browser {
    pub const ALL: [Browser; 4] = [
        Browser::Edge,
        Browser::Chrome,
        Browser::Brave,
        Browser::Firefox,
    ];

    /// Its name, which no language translates.
    pub fn name(self) -> &'static str {
        match self {
            Browser::Edge => "Microsoft Edge",
            Browser::Chrome => "Google Chrome",
            Browser::Brave => "Brave",
            Browser::Firefox => "Firefox",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Browser::Edge => "edge",
            Browser::Chrome => "chrome",
            Browser::Brave => "brave",
            Browser::Firefox => "firefox",
        }
    }

    /// Where it keeps its profiles, under the local application data.
    fn home(self) -> &'static [&'static str] {
        match self {
            Browser::Edge => &["Microsoft", "Edge", "User Data"],
            Browser::Chrome => &["Google", "Chrome", "User Data"],
            Browser::Brave => &["BraveSoftware", "Brave-Browser", "User Data"],
            // Its profiles' folder in one piece: "Profiles" alone is a text
            // of the app's (the strings' check reads every literal).
            Browser::Firefox => &["Mozilla", r"Firefox\Profiles"],
        }
    }
}

impl What {
    /// Every row, in the card's order (`07` P7's).
    pub fn all() -> Vec<What> {
        let mut all = vec![
            What::Temp,
            What::WindowsTemp,
            What::UpdateCache,
            What::DeliveryOptimisation,
            What::Thumbnails,
            What::CrashDumps,
            What::ShaderCaches,
        ];
        all.extend(Browser::ALL.map(What::Browser));
        all.extend([
            What::Replay,
            What::RecycleBin,
            What::Downloads,
            What::WindowsOld,
        ]);
        all
    }

    /// Its name in the settings.
    pub fn key(self) -> String {
        match self {
            What::Temp => "temp".into(),
            What::WindowsTemp => "windows-temp".into(),
            What::UpdateCache => "update-cache".into(),
            What::DeliveryOptimisation => "delivery-optimisation".into(),
            What::Thumbnails => "thumbnails".into(),
            What::CrashDumps => "crash-dumps".into(),
            What::ShaderCaches => "shader-caches".into(),
            What::Browser(b) => format!("browser-{}", b.key()),
            What::Replay => "replay".into(),
            What::RecycleBin => "recycle-bin".into(),
            What::Downloads => "downloads".into(),
            What::WindowsOld => "windows-old".into(),
        }
    }

    pub fn from_key(key: &str) -> Option<What> {
        What::all().into_iter().find(|w| w.key() == key)
    }

    /// Ticked until the person says otherwise: as Windows 11's Temporary
    /// files page ticks them (caches and leftovers; not the Recycle Bin,
    /// the downloads, the old Windows, a browser, nor what needs rights
    /// to even be seen).
    pub fn ticked_at_first(self) -> bool {
        matches!(
            self,
            What::Temp
                | What::UpdateCache
                | What::DeliveryOptimisation
                | What::Thumbnails
                | What::CrashDumps
                | What::ShaderCaches
                | What::Replay
        )
    }

    /// What goes cannot be had back: not a cache an app makes again.
    pub fn permanent(self) -> bool {
        matches!(self, What::RecycleBin | What::Downloads | What::WindowsOld)
    }

    /// Some of it is the machine's, which only an administrator may
    /// delete (the elevated task cleans that part).
    pub fn needs_rights(self) -> bool {
        matches!(
            self,
            What::WindowsTemp
                | What::UpdateCache
                | What::DeliveryOptimisation
                | What::CrashDumps
                | What::ShaderCaches
                | What::WindowsOld
        )
    }
}

/// The folders cleaning knows: as Windows names them
/// ([`Places::here`]), or a test's own tree.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Places {
    /// The person's profile (`C:\Users\name`).
    pub profile: PathBuf,
    /// Its local application data.
    pub local: PathBuf,
    /// Windows' folder.
    pub windows: PathBuf,
    /// The programs' data shared by every user (`C:\ProgramData`).
    pub program_data: PathBuf,
    /// The root of Windows' drive (`C:\`).
    pub system_drive: PathBuf,
    /// The person's Downloads folder.
    pub downloads: PathBuf,
    /// The person's other folders (Documents, Desktop, Pictures and so on):
    /// Downloads may have been moved onto one.
    pub own: Vec<PathBuf>,
    /// VANTA's replay folders: its own and the one chosen for it.
    pub replay: Vec<PathBuf>,
}

/// Which files of a place go.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    /// Everything in it.
    All,
    /// What nobody has written or opened for this long (by the newest of
    /// its times), and the folders left empty.
    Untouched(Duration),
    /// Files in the place itself (not below) whose names match one of
    /// these, `*` standing for any run of characters.
    Named(&'static [&'static str]),
    /// A replay's pieces (`replay-<process>-<n>.bin`) whose process has
    /// ended.
    Replay,
}

/// A place and what of it goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub root: PathBuf,
    pub rule: Rule,
    /// The place goes too, once emptied (the old Windows).
    pub whole: bool,
    /// Only an administrator may delete in it.
    pub machine: bool,
}

/// Windows' Disk Cleanup leaves temporary files alone for a week.
pub const WEEK: Duration = Duration::from_secs(7 * 24 * 3600);

fn spot(root: PathBuf, rule: Rule) -> Spot {
    Spot {
        root,
        rule,
        whole: false,
        machine: false,
    }
}

fn machine(root: PathBuf, rule: Rule) -> Spot {
    Spot {
        machine: true,
        ..spot(root, rule)
    }
}

fn under(base: &Path, parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(base.to_path_buf(), |p, part| p.join(part))
}

/// The places `what` cleans (downloads untouched for `days` days). The
/// Recycle Bin and Delivery Optimisation have none: Windows empties them
/// itself.
pub fn spots(what: What, p: &Places, days: u16) -> Vec<Spot> {
    let local = |parts: &[&str]| under(&p.local, parts);
    match what {
        What::Temp => vec![spot(local(&["Temp"]), Rule::Untouched(WEEK))],
        What::WindowsTemp => vec![machine(p.windows.join("Temp"), Rule::Untouched(WEEK))],
        What::UpdateCache => vec![machine(
            under(&p.windows, &["SoftwareDistribution", "Download"]),
            Rule::All,
        )],
        What::DeliveryOptimisation | What::RecycleBin => Vec::new(),
        What::Thumbnails => vec![spot(
            local(&["Microsoft", "Windows", "Explorer"]),
            Rule::Named(&["thumbcache_*.db"]),
        )],
        What::CrashDumps => {
            let wer =
                |base: &Path, queue: &str| under(base, &["Microsoft", "Windows", "WER", queue]);
            let windows_wer = p.program_data.clone();
            vec![
                spot(local(&["CrashDumps"]), Rule::All),
                spot(wer(&p.local, "ReportArchive"), Rule::All),
                spot(wer(&p.local, "ReportQueue"), Rule::All),
                machine(p.windows.join("Minidump"), Rule::Named(&["*.dmp"])),
                machine(p.windows.clone(), Rule::Named(&["MEMORY.DMP"])),
                machine(wer(&windows_wer, "ReportArchive"), Rule::All),
                machine(wer(&windows_wer, "ReportQueue"), Rule::All),
            ]
        }
        What::ShaderCaches => vec![
            spot(local(&["D3DSCache"]), Rule::All),
            spot(local(&["NVIDIA", "DXCache"]), Rule::All),
            spot(local(&["NVIDIA", "GLCache"]), Rule::All),
            spot(local(&["AMD", "DxCache"]), Rule::All),
            spot(local(&["AMD", "DxcCache"]), Rule::All),
            spot(local(&["AMD", "VkCache"]), Rule::All),
            machine(
                under(&p.program_data, &["NVIDIA Corporation", "NV_Cache"]),
                Rule::All,
            ),
        ],
        What::Browser(b) => browser_spots(b, &local(b.home())),
        What::Replay => p
            .replay
            .iter()
            .map(|dir| spot(dir.clone(), Rule::Replay))
            .collect(),
        What::Downloads => vec![spot(
            p.downloads.clone(),
            Rule::Untouched(Duration::from_secs(u64::from(days.max(1)) * 24 * 3600)),
        )],
        What::WindowsOld => vec![Spot {
            whole: true,
            ..machine(p.system_drive.join("Windows.old"), Rule::All)
        }],
    }
}

/// A browser's caches: each profile's, as the browser names them.
fn browser_spots(b: Browser, home: &Path) -> Vec<Spot> {
    let Ok(entries) = std::fs::read_dir(home) else {
        return Vec::new();
    };
    let mut profiles: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    profiles.sort();
    let mut out = Vec::new();
    for profile in profiles {
        let caches: &[&str] = match b {
            Browser::Firefox => &["cache2"],
            _ => &["Cache", "Code Cache", "GPUCache"],
        };
        // A Chromium profile has its Preferences; the folders beside them
        // (crash reports, the browser's own) are not profiles.
        if b != Browser::Firefox && !profile.join("Preferences").is_file() {
            continue;
        }
        for cache in caches {
            let root = profile.join(cache);
            if root.is_dir() {
                out.push(spot(root, Rule::All));
            }
        }
    }
    out
}

/// Whether `b`'s profiles are on this computer.
pub fn has_browser(b: Browser, p: &Places) -> bool {
    under(&p.local, b.home()).is_dir()
}

/// A place may be cleaned: none that is a drive's root or holds Windows,
/// the programs' data, the profile or its local data (a Downloads folder
/// moved to `D:\`, a profile moved into Windows' folder). A place whose
/// rule only takes named files in it is not looked below, and may be
/// Windows' own folder (its memory dump).
pub fn safe_root(s: &Spot, p: &Places) -> bool {
    if !s.root.is_absolute() || s.root.parent().is_none() {
        return false;
    }
    if matches!(s.rule, Rule::Named(_)) {
        return true;
    }
    [&p.windows, &p.program_data, &p.profile, &p.local]
        .into_iter()
        .chain(&p.own)
        .all(|known| !holds(&s.root, known))
}

/// `folder` is `path` or one above it, their letters' case ignored as
/// Windows does.
fn holds(folder: &Path, path: &Path) -> bool {
    let mut parts = path.components();
    folder.components().all(|f| {
        parts.next().is_some_and(|p| {
            p.as_os_str().to_string_lossy().to_lowercase()
                == f.as_os_str().to_string_lossy().to_lowercase()
        })
    })
}

/// `path` lies inside `root`, below it.
pub fn inside(root: &Path, path: &Path) -> bool {
    path != root && path.starts_with(root)
}

/// `name` matches `pattern` (`*` any run of characters), case ignored.
pub fn matches(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (
        pattern.to_lowercase().chars().collect(),
        name.to_lowercase().chars().collect(),
    );
    // The classic two-pointer match with one star remembered.
    let (mut i, mut j, mut star, mut back) = (0, 0, None, 0);
    while j < n.len() {
        if i < p.len() && p[i] == '*' {
            star = Some(i);
            back = j;
            i += 1;
        } else if i < p.len() && p[i] == n[j] {
            i += 1;
            j += 1;
        } else if let Some(s) = star {
            i = s + 1;
            back += 1;
            j = back;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// The process a replay piece's name says made it.
fn replay_owner(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("replay-")?;
    if !name.ends_with(".bin") {
        return None;
    }
    rest.split('-').next()?.parse().ok()
}

/// How much a place holds that can go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Size {
    pub bytes: u64,
    pub files: u64,
    /// Some of it could not be looked into (only an administrator may).
    pub partly: bool,
}

impl Size {
    pub fn add(&mut self, other: Size) {
        self.bytes += other.bytes;
        self.files += other.files;
        self.partly |= other.partly;
    }
}

/// What a cleaning took away.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Removed {
    pub bytes: u64,
    pub files: u64,
    /// Files that stayed (in use, or not to be deleted with these rights).
    pub left: u64,
}

impl Removed {
    pub fn add(&mut self, other: Removed) {
        self.bytes += other.bytes;
        self.files += other.files;
        self.left += other.left;
    }
}

/// The newest of a file's times.
fn touched(m: &std::fs::Metadata) -> Option<SystemTime> {
    [m.modified().ok(), m.accessed().ok(), m.created().ok()]
        .into_iter()
        .flatten()
        .max()
}

/// When a folder was last made or written to: not when it was read, which
/// looking into it (this module's own walk) changes.
fn written(m: &std::fs::Metadata) -> Option<SystemTime> {
    [m.modified().ok(), m.created().ok()]
        .into_iter()
        .flatten()
        .max()
}

/// A link (a junction, a symbolic link, any reparse point): removed
/// itself, never looked through.
fn is_link(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        m.file_attributes() & REPARSE_POINT != 0 || m.file_type().is_symlink()
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}

/// The rule takes this entry (a file, or a link) at `depth` (0: in the
/// place itself).
fn taken(rule: &Rule, name: &str, m: &std::fs::Metadata, depth: usize, now: SystemTime) -> bool {
    match rule {
        Rule::All => true,
        Rule::Untouched(age) => {
            touched(m).is_some_and(|t| now.duration_since(t).is_ok_and(|d| d >= *age))
        }
        Rule::Named(names) => depth == 0 && names.iter().any(|n| matches(n, name)),
        Rule::Replay => depth == 0 && replay_owner(name).is_some_and(|pid| !os::alive(pid)),
    }
}

/// The rule looks below the place itself.
fn deep(rule: &Rule) -> bool {
    matches!(rule, Rule::All | Rule::Untouched(_))
}

/// Whether Windows notes when a file was last opened. It mostly does not
/// where its drive is a large one: a file in daily use then looks untouched.
#[cfg(windows)]
pub fn opens_are_noted() -> bool {
    self::windows::opens_are_noted()
}

/// The place is there to be cleaned: a folder, not a link.
fn usable(root: &Path) -> bool {
    std::fs::symlink_metadata(root).is_ok_and(|m| m.is_dir() && !is_link(&m))
}

/// What of `s` can go now: files no program holds open against deleting
/// (one held is in use and stays). Nothing is changed.
pub fn measure(s: &Spot, p: &Places, now: SystemTime) -> Size {
    let mut size = Size::default();
    if !safe_root(s, p) || !usable(&s.root) {
        return size;
    }
    let mut stack = vec![(s.root.clone(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            size.partly = true;
            continue;
        };
        for e in entries.flatten() {
            let Ok(m) = e.metadata() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if m.is_dir() && !is_link(&m) {
                if deep(&s.rule) {
                    stack.push((e.path(), depth + 1));
                }
                continue;
            }
            if taken(&s.rule, &name, &m, depth, now) && !os::in_use(&e.path()) {
                size.bytes += m.len();
                size.files += 1;
            }
        }
    }
    size
}

/// Deletes what `s`'s rule takes, never outside it, never through a link.
/// In the elevated task, after [`take_rights`], files only an
/// administrator may delete go too.
pub fn clean(s: &Spot, p: &Places, now: SystemTime) -> Removed {
    let mut out = Removed::default();
    if !safe_root(s, p) || !usable(&s.root) {
        return out;
    }
    let Some(ground) = os::Ground::of(&s.root, s.machine) else {
        return out;
    };
    clean_dir(s, &ground, &s.root, 0, now, &mut out);
    if s.whole && std::fs::read_dir(&s.root).is_ok_and(|mut d| d.next().is_none()) {
        let _ = ground.delete(&s.root, true);
    }
    out
}

/// `dir`'s entries the rule takes, deleted; its folders cleaned first.
/// Whether `dir` is empty afterwards. A folder may be swapped for a link
/// between a look at it and what is done in it: `ground` looks at each file
/// again, once it is open.
fn clean_dir(
    s: &Spot,
    ground: &os::Ground,
    dir: &Path,
    depth: usize,
    now: SystemTime,
    out: &mut Removed,
) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut empty = true;
    for e in entries.flatten() {
        let path = e.path();
        // Every path is built from the place's own entries; this stays
        // as the rule's last word.
        if !inside(&s.root, &path) {
            empty = false;
            continue;
        }
        let Ok(m) = e.metadata() else {
            empty = false;
            continue;
        };
        let name = e.file_name().to_string_lossy().into_owned();
        if m.is_dir() && !is_link(&m) {
            let emptied = deep(&s.rule) && clean_dir(s, ground, &path, depth + 1, now, out);
            // A folder left empty goes, unless something new was made in
            // it lately (an app's folder in use).
            let gone = emptied
                && match &s.rule {
                    Rule::Untouched(age) => {
                        written(&m).is_some_and(|t| now.duration_since(t).is_ok_and(|d| d >= *age))
                    }
                    _ => true,
                }
                && ground.delete(&path, true);
            empty &= gone;
            continue;
        }
        if !taken(&s.rule, &name, &m, depth, now) {
            empty = false;
            continue;
        }
        if ground.delete(&path, m.is_dir()) {
            out.bytes += m.len();
            out.files += 1;
        } else {
            out.left += 1;
            empty = false;
        }
    }
    empty
}

/// How much `what` holds that can go, its places measured in turn.
pub fn measure_all(what: What, p: &Places, days: u16, now: SystemTime) -> Size {
    let mut size = Size::default();
    for s in spots(what, p, days) {
        size.add(measure(&s, p, now));
    }
    size
}

/// `what`'s places cleaned: the person's only, or the machine's only (the
/// elevated task's part).
pub fn clean_all(what: What, p: &Places, days: u16, machine: bool, now: SystemTime) -> Removed {
    let mut out = Removed::default();
    for s in spots(what, p, days)
        .into_iter()
        .filter(|s| s.machine == machine)
    {
        out.add(clean(&s, p, now));
    }
    out
}

#[cfg(windows)]
pub use self::windows::{
    clean_delivery_optimisation, delivery_optimisation_size, empty_recycle_bin, free_space,
    recycle_bin, take_rights,
};

#[cfg(windows)]
impl Places {
    /// The folders as Windows names them for this account, VANTA's replay
    /// folders given.
    pub fn here(replay: Vec<PathBuf>) -> Option<Places> {
        self::windows::places(replay)
    }
}

/// What cleaning asks of the system.
mod os {
    #[cfg(not(windows))]
    use std::path::Path;

    #[cfg(windows)]
    pub use super::windows::{alive, in_use, Ground};

    #[cfg(not(windows))]
    pub fn alive(_pid: u32) -> bool {
        true
    }

    #[cfg(not(windows))]
    pub fn in_use(_path: &Path) -> bool {
        false
    }

    #[cfg(not(windows))]
    pub struct Ground;

    #[cfg(not(windows))]
    impl Ground {
        pub fn of(_root: &Path, _machine: bool) -> Option<Ground> {
            Some(Ground)
        }

        pub fn delete(&self, path: &Path, dir: bool) -> bool {
            if dir {
                std::fs::remove_dir(path).is_ok()
            } else {
                std::fs::remove_file(path).is_ok()
            }
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use super::{Places, Size};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use windows::core::{w, GUID, PCWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_SHARING_VIOLATION, HANDLE, LUID, STILL_ACTIVE,
    };
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_BACKUP_NAME,
        SE_PRIVILEGE_ENABLED, SE_RESTORE_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FileDispositionInfo, FileDispositionInfoEx, GetDiskFreeSpaceExW,
        GetFinalPathNameByHandleW, SetFileInformationByHandle, DELETE,
        FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
        FILE_DISPOSITION_INFO_EX_FLAGS, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_NAME_OPENED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GETFINALPATHNAMEBYHANDLE_FLAGS, OPEN_EXISTING, VOLUME_NAME_NONE,
        VOLUME_NAME_NT,
    };
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData,
        FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_Videos,
        FOLDERID_Windows, SHEmptyRecycleBinW, SHGetKnownFolderPath, SHQueryRecycleBinW,
        KF_FLAG_DONT_VERIFY, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
        SHQUERYRBINFO,
    };

    /// Windows' own PowerShell, for Delivery Optimisation's cmdlets.
    const NO_WINDOW: u32 = 0x0800_0000;

    /// A handle that closes itself.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: a handle this owns, closed once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// `path` as Windows takes it, past 260 characters too.
    fn wide(path: &Path) -> Vec<u16> {
        let mut text: Vec<u16> = path.as_os_str().encode_wide().collect();
        let long = text.len() >= 248;
        let prefixed = text.starts_with(&[92, 92]);
        if long && !prefixed {
            let mut with: Vec<u16> = r"\\?\".encode_utf16().collect();
            with.append(&mut text);
            text = with;
        }
        text.push(0);
        text
    }

    /// `path` opened to be deleted (itself, a link not followed), shared
    /// with whoever holds it.
    fn open_to_delete(path: &Path) -> windows::core::Result<Handle> {
        open_to(path, DELETE.0)
    }

    /// `path` opened for `what`, as above.
    fn open_to(path: &Path, what: u32) -> windows::core::Result<Handle> {
        let name = wide(path);
        // SAFETY: a name that outlives the call.
        let h = unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                what,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        }?;
        Ok(Handle(h))
    }

    /// A program holds `path` open against its deletion. One this account
    /// may not delete is not counted as in use: an administrator may.
    pub fn in_use(path: &Path) -> bool {
        match open_to_delete(path) {
            Ok(_) => false,
            Err(e) => e.code() == ERROR_SHARING_VIOLATION.to_hresult(),
        }
    }

    /// Where the open `h` really is, every link on the way followed: with its
    /// volume as Windows' core names it, or from the volume's root on.
    fn really_at(h: &Handle, volume: GETFINALPATHNAMEBYHANDLE_FLAGS) -> Option<String> {
        let mut room = vec![0u16; 1024];
        let how = GETFINALPATHNAMEBYHANDLE_FLAGS(volume.0 | FILE_NAME_OPENED.0);
        loop {
            // SAFETY: a live handle and a buffer that outlives the call.
            let n = unsafe { GetFinalPathNameByHandleW(h.0, &mut room, how) };
            match n as usize {
                0 => return None,
                n if n < room.len() => {
                    return Some(String::from_utf16_lossy(&room[..n]).to_lowercase());
                }
                n => room.resize(n + 1, 0),
            }
        }
    }

    /// The place being cleaned, as Windows has it: what lies elsewhere is
    /// not deleted, whatever its path says. Where every account may make
    /// folders, one could be swapped for a link to a folder that only an
    /// administrator may change, just before it is cleaned as one.
    pub struct Ground(String);

    impl Ground {
        /// The folder `root`; one of the `machine`'s only when no link leads
        /// to it either.
        pub fn of(root: &Path, machine: bool) -> Option<Ground> {
            let h = open_to(root, FILE_READ_ATTRIBUTES.0).ok()?;
            if machine {
                let written = root.to_string_lossy().to_lowercase();
                let at = written.find(':').map_or(&*written, |c| &written[c + 1..]);
                if really_at(&h, VOLUME_NAME_NONE)? != at {
                    return None;
                }
            }
            Some(Ground(really_at(&h, VOLUME_NAME_NT)?))
        }

        /// `path` (a file, an empty folder, a link) deleted: at once from the
        /// folder, read-only or not. Nothing outside the place.
        pub fn delete(&self, path: &Path, _dir: bool) -> bool {
            let Ok(h) = open_to(path, DELETE.0) else {
                return false;
            };
            let inside = really_at(&h, VOLUME_NAME_NT).is_some_and(|at| {
                at.strip_prefix(&self.0)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
            });
            inside && (gone_at_once(&h) || gone_when_closed(&h))
        }
    }

    /// On the drives that cannot do it at once (exFAT, FAT32, many a
    /// network's): the file goes when nobody has it open any more.
    fn gone_when_closed(h: &Handle) -> bool {
        let gone = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: the structure lives through the call, its size given.
        unsafe {
            SetFileInformationByHandle(
                h.0,
                FileDispositionInfo,
                (&raw const gone).cast(),
                std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        }
        .is_ok()
    }

    fn gone_at_once(h: &Handle) -> bool {
        let gone = FILE_DISPOSITION_INFO_EX {
            Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
                FILE_DISPOSITION_FLAG_DELETE.0
                    | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
                    | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
            ),
        };
        // SAFETY: the structure lives through the call, its size given.
        unsafe {
            SetFileInformationByHandle(
                h.0,
                FileDispositionInfoEx,
                (&raw const gone).cast(),
                std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
            )
        }
        .is_ok()
    }

    /// The process `pid` runs.
    pub fn alive(pid: u32) -> bool {
        // SAFETY: plain calls; the handle is closed by its owner.
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return false;
            };
            let h = Handle(h);
            let mut code = 0u32;
            GetExitCodeProcess(h.0, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32
        }
    }

    /// The elevated task's rights to delete what Windows' installer owns
    /// (the old Windows): backup and restore, which an administrator has
    /// but does not use until asked.
    pub fn take_rights() -> bool {
        // SAFETY: plain calls on this process's own token, closed by its
        // owner; the structure lives through the call.
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token).is_err() {
                return false;
            }
            let token = Handle(token);
            [SE_BACKUP_NAME, SE_RESTORE_NAME].into_iter().all(|name| {
                let mut luid = LUID::default();
                if LookupPrivilegeValueW(PCWSTR::null(), name, &mut luid).is_err() {
                    return false;
                }
                let state = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    Privileges: [LUID_AND_ATTRIBUTES {
                        Luid: luid,
                        Attributes: SE_PRIVILEGE_ENABLED,
                    }],
                };
                AdjustTokenPrivileges(token.0, false, Some(&state), 0, None, None).is_ok()
            })
        }
    }

    fn known(id: &GUID) -> Option<PathBuf> {
        // SAFETY: Windows' string, copied, then freed once.
        unsafe {
            // One that was deleted, or is on a drive that is not there, has
            // a path all the same.
            let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
            let text = std::ffi::OsString::from_wide(p.as_wide());
            CoTaskMemFree(Some(p.0 as *const _));
            Some(PathBuf::from(text))
        }
    }

    pub fn opens_are_noted() -> bool {
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: a number's room and its size, both outliving the call.
        let read = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!(r"SYSTEM\CurrentControlSet\Control\FileSystem"),
                w!("NtfsDisableLastAccessUpdate"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut value).cast()),
                Some(&mut size),
            )
        };
        // Odd: off, whoever chose it; the highest bit says who.
        read.is_ok() && value & 1 == 0
    }

    pub fn places(replay: Vec<PathBuf>) -> Option<Places> {
        let windows = known(&FOLDERID_Windows)?;
        let system_drive = windows.ancestors().last()?.to_path_buf();
        Some(Places {
            profile: known(&FOLDERID_Profile)?,
            local: known(&FOLDERID_LocalAppData)?,
            program_data: known(&FOLDERID_ProgramData)?,
            // An empty path is no place to clean.
            downloads: known(&FOLDERID_Downloads).unwrap_or_default(),
            own: [
                FOLDERID_Documents,
                FOLDERID_Desktop,
                FOLDERID_Pictures,
                FOLDERID_Music,
                FOLDERID_Videos,
            ]
            .iter()
            .filter_map(known)
            .collect(),
            windows,
            system_drive,
            replay,
        })
    }

    /// The Recycle Bin on every drive.
    pub fn recycle_bin() -> Option<Size> {
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure lives through the call, its size in it.
        unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.ok()?;
        Some(Size {
            bytes: u64::try_from(info.i64Size).unwrap_or(0),
            files: u64::try_from(info.i64NumItems).unwrap_or(0),
            partly: false,
        })
    }

    /// The Recycle Bin emptied on every drive, without Windows asking.
    pub fn empty_recycle_bin() -> bool {
        // SAFETY: a plain call.
        unsafe {
            SHEmptyRecycleBinW(
                None,
                PCWSTR::null(),
                SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
            )
        }
        .is_ok()
            // An empty bin answers with an error.
            || recycle_bin().is_some_and(|s| s.files == 0)
    }

    fn powershell(script: &str) -> Option<std::process::Output> {
        let root = std::env::var_os("SystemRoot")?;
        let exe = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        std::process::Command::new(exe)
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .creation_flags(NO_WINDOW)
            .output()
            .ok()
    }

    /// Delivery Optimisation's cache, as Windows' own cmdlet counts it
    /// (it needs no rights).
    pub fn delivery_optimisation_size() -> Option<u64> {
        let out = powershell("(Get-DeliveryOptimizationPerfSnap).CacheSizeBytes")?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }

    /// Delivery Optimisation's cache emptied by Windows' own cmdlet (the
    /// elevated task's).
    pub fn clean_delivery_optimisation() -> bool {
        powershell("Delete-DeliveryOptimizationCache -Force -ErrorAction Stop")
            .is_some_and(|o| o.status.success())
    }

    /// The free space on the drive that holds `path`.
    pub fn free_space(path: &Path) -> Option<u64> {
        let name = wide(path);
        let mut free = 0u64;
        // SAFETY: a name that outlives the call; one value written.
        unsafe { GetDiskFreeSpaceExW(PCWSTR(name.as_ptr()), Some(&mut free), None, None) }.ok()?;
        Some(free)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn tree(name: &str) -> PathBuf {
            let name = format!("vanta-ground-{name}-{}", std::process::id());
            let root = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("place")).unwrap();
            std::fs::create_dir_all(root.join("outside")).unwrap();
            root
        }

        fn link(at: &Path, to: &Path) {
            let made = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(at)
                .arg(to)
                .output()
                .unwrap();
            assert!(made.status.success());
        }

        /// A folder in the place, swapped for a link after it was looked at:
        /// the path says "inside", the file is not.
        #[test]
        fn a_file_outside_the_place_is_not_deleted_whatever_its_path_says() {
            let root = tree("swap");
            let place = root.join("place");
            std::fs::write(root.join("outside").join("kept"), "x").unwrap();
            std::fs::write(place.join("goes"), "x").unwrap();
            let ground = Ground::of(&place, false).unwrap();
            link(&place.join("sub"), &root.join("outside"));
            assert!(!ground.delete(&place.join("sub").join("kept"), false));
            assert!(root.join("outside").join("kept").exists());
            assert!(ground.delete(&place.join("goes"), false));
            assert!(ground.delete(&place.join("sub"), true), "the link itself");
            assert!(root.join("outside").join("kept").exists());
            std::fs::remove_dir_all(&root).unwrap();
        }

        #[test]
        fn a_place_of_the_machine_s_behind_a_link_is_left() {
            let root = tree("way");
            std::fs::create_dir(root.join("outside").join("cache")).unwrap();
            let way = root.join("place").join("way");
            link(&way, &root.join("outside"));
            assert!(Ground::of(&way.join("cache"), true).is_none());
            assert!(Ground::of(&way.join("cache"), false).is_some());
            assert!(Ground::of(&root.join("outside").join("cache"), true).is_some());
            std::fs::remove_dir(&way).unwrap();
            std::fs::remove_dir_all(&root).unwrap();
        }

        /// How a file goes from exFAT and FAT32, which cannot do it at once.
        #[test]
        fn a_file_goes_when_it_is_closed() {
            let root = tree("close");
            let file = root.join("place").join("x");
            std::fs::write(&file, "x").unwrap();
            let h = open_to(&file, DELETE.0).unwrap();
            assert!(gone_when_closed(&h));
            drop(h);
            assert!(!file.exists());
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_as_windows_patterns_do() {
        assert!(matches("thumbcache_*.db", "thumbcache_256.db"));
        assert!(matches("thumbcache_*.db", "THUMBCACHE_idx.DB"));
        assert!(!matches("thumbcache_*.db", "iconcache_256.db"));
        assert!(!matches("thumbcache_*.db", "thumbcache_256.db.bak"));
        assert!(matches("*.dmp", "a.dmp"));
        assert!(matches("MEMORY.DMP", "memory.dmp"));
        assert!(!matches("MEMORY.DMP", "memory.dmp1"));
        assert!(matches("*", ""));
    }

    #[test]
    fn replay_pieces_name_their_process() {
        assert_eq!(replay_owner("replay-4120-7.bin"), Some(4120));
        assert_eq!(replay_owner("replay-x-7.bin"), None);
        assert_eq!(replay_owner("replay-4120-7.mp4"), None);
        assert_eq!(replay_owner("clip.bin"), None);
    }

    #[test]
    fn keys_go_both_ways() {
        for w in What::all() {
            assert_eq!(What::from_key(&w.key()), Some(w));
        }
        assert_eq!(What::from_key("nothing"), None);
        assert_eq!(What::all().len(), 15);
    }

    fn places(root: &Path) -> Places {
        let profile = root.join("Users").join("me");
        Places {
            local: profile.join("AppData").join("Local"),
            downloads: profile.join("Downloads"),
            profile,
            windows: root.join("Windows"),
            program_data: root.join("ProgramData"),
            system_drive: root.to_path_buf(),
            replay: vec![root.join("vanta").join("replay")],
            own: Vec::new(),
        }
    }

    #[test]
    fn no_place_holds_what_must_stay() {
        let p = places(Path::new(r"C:\"));
        // Downloads moved to a drive's root, or onto the profile.
        let mut moved = p.clone();
        moved.downloads = PathBuf::from(r"D:\");
        let s = &spots(What::Downloads, &moved, 30)[0];
        assert!(!safe_root(s, &moved));
        moved.downloads = p.profile.clone();
        assert!(!safe_root(&spots(What::Downloads, &moved, 30)[0], &moved));
        // Its letters written otherwise, as Windows lets one: the whole
        // profile was cleaned.
        moved.downloads = PathBuf::from(r"c:\users\ME");
        assert!(!safe_root(&spots(What::Downloads, &moved, 30)[0], &moved));
        // Or onto the documents.
        moved.own = vec![PathBuf::from(r"D:\Papers")];
        moved.downloads = PathBuf::from(r"d:\papers");
        assert!(!safe_root(&spots(What::Downloads, &moved, 30)[0], &moved));
        moved.downloads = PathBuf::from(r"d:\papers\in");
        assert!(safe_root(&spots(What::Downloads, &moved, 30)[0], &moved));
        moved.downloads = PathBuf::new();
        assert!(!safe_root(&spots(What::Downloads, &moved, 30)[0], &moved));
        moved.downloads = PathBuf::from(r"D:\Downloads");
        assert!(safe_root(&spots(What::Downloads, &moved, 30)[0], &moved));
        // Windows' folder only for its named dump.
        for s in spots(What::CrashDumps, &p, 0) {
            assert!(safe_root(&s, &p), "{s:?}");
        }
        let windows = spot(p.windows.clone(), Rule::All);
        assert!(!safe_root(&windows, &p));
        // Every place of every row lies under a known folder.
        for w in What::all() {
            for s in spots(w, &p, 30) {
                assert!(safe_root(&s, &p), "{w:?} {s:?}");
                let known = [
                    &p.local,
                    &p.windows,
                    &p.program_data,
                    &p.system_drive,
                    &p.downloads,
                ];
                assert!(known.iter().any(|k| s.root.starts_with(k)), "{w:?}");
            }
        }
    }
}
