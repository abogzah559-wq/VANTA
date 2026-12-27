//! "Export report" (`01` §10, `03` F4.3; General → Diagnostics): one zip
//! of what helps find a fault — the debug log and the one before it, the
//! crash logs (not the dumps, which hold the process's memory), the
//! settings, and the capability table — with nothing that names the
//! person, their PC or their folders ([`Personal::redact`]).
//!
//! It is saved where the person chooses, in Downloads at first, and
//! Explorer opens with it selected, as 0.1.0's "Collect diagnostics" did.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use vanta_core::os::caps;

/// Folders a path may start with, by the variable that stands for each:
/// Windows' own and the person's. A path under none of them is left out
/// whole.
const FOLDERS: [&str; 13] = [
    "SystemRoot",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramData",
    "PUBLIC",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "TEMP",
    "TMP",
    "OneDrive",
    "OneDriveConsumer",
    "OneDriveCommercial",
];

/// What stands for a path under none of [`FOLDERS`].
pub const PATH: &str = "<path>";

/// What would name the person or their PC in a report, and what is
/// written in its place.
#[derive(Debug)]
pub struct Personal {
    /// Folders and their variable (`%APPDATA%`), the longest first.
    folders: Vec<(Vec<char>, String)>,
    /// Names, each as a whole word: the user's, their profile folder's,
    /// the PC's, its domain's.
    names: Vec<(Vec<char>, &'static str)>,
}

impl Personal {
    /// This person's and this PC's, from the environment.
    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    /// From the environment variables `var` gives.
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Self {
        let get = |name: &str| {
            var(name)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let mut folders: Vec<(Vec<char>, String)> = Vec::new();
        for name in FOLDERS {
            let Some(value) = get(name) else { continue };
            let value = value.trim_end_matches(['\\', '/']);
            // A drive's root ("C:") would take every path of the drive.
            if value.chars().count() <= 3 || folders.iter().any(|(f, _)| same(f, value)) {
                continue;
            }
            folders.push((value.chars().collect(), format!("%{name}%")));
        }
        folders.sort_by_key(|(f, _)| std::cmp::Reverse(f.len()));
        let computer = get("COMPUTERNAME");
        let profile = get("USERPROFILE").and_then(|p| {
            Path::new(&p)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        });
        let mut names: Vec<(Vec<char>, &'static str)> = Vec::new();
        for (value, stand_in) in [
            (get("USERNAME"), "<user>"),
            (profile, "<user>"),
            (computer.clone(), "<computer>"),
            (get("USERDOMAIN"), "<domain>"),
            (get("USERDNSDOMAIN"), "<domain>"),
        ] {
            let Some(value) = value else { continue };
            if names.iter().any(|(n, _)| same(n, &value)) {
                continue;
            }
            names.push((value.chars().collect(), stand_in));
        }
        names.sort_by_key(|(n, _)| std::cmp::Reverse(n.len()));
        Self { folders, names }
    }

    /// `text` with every path under a folder of [`FOLDERS`] starting with
    /// its variable, every other path (another drive's, another profile's,
    /// a share's) written as [`PATH`], and every name as `<user>`,
    /// `<computer>` or `<domain>`. Paths may be written with either slash,
    /// doubled as in JSON or Rust's debug form, in any case.
    pub fn redact(&self, text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        'next: while i < chars.len() {
            let before = i.checked_sub(1).map(|b| chars[b]);
            if !before.is_some_and(char::is_alphanumeric) {
                for (folder, var) in &self.folders {
                    if let Some(end) = path_match(&chars, i, folder) {
                        out.push_str(var);
                        i = end;
                        continue 'next;
                    }
                }
                if starts_path(&chars, i, before) {
                    out.push_str(PATH);
                    i = path_end(&chars, i);
                    continue;
                }
                for (name, stand_in) in &self.names {
                    if let Some(end) = word_match(&chars, i, name) {
                        out.push_str(stand_in);
                        i = end;
                        continue 'next;
                    }
                }
            }
            out.push(chars[i]);
            i += 1;
        }
        out
    }
}

/// Whether `a` and `b` are the same, letter case aside.
fn same(a: &[char], b: &str) -> bool {
    a.len() == b.chars().count() && a.iter().zip(b.chars()).all(|(x, y)| eq(*x, y))
}

fn eq(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

fn is_separator(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Where `folder` ends if `chars` holds it at `at` (each separator as one
/// or more of either), followed by the end, a separator or no more of a
/// name.
fn path_match(chars: &[char], at: usize, folder: &[char]) -> Option<usize> {
    let mut i = at;
    for &f in folder {
        if is_separator(f) {
            if !chars.get(i).copied().is_some_and(is_separator) {
                return None;
            }
            while chars.get(i).copied().is_some_and(is_separator) {
                i += 1;
            }
        } else {
            if !chars.get(i).is_some_and(|&c| eq(c, f)) {
                return None;
            }
            i += 1;
        }
    }
    (!chars.get(i).is_some_and(|&c| is_name(c))).then_some(i)
}

/// Where `name` ends if `chars` holds it at `at` as a whole word.
fn word_match(chars: &[char], at: usize, name: &[char]) -> Option<usize> {
    let end = at + name.len();
    let held = chars
        .get(at..end)?
        .iter()
        .zip(name)
        .all(|(c, n)| eq(*c, *n));
    (held && !chars.get(end).is_some_and(|&c| is_name(c))).then_some(end)
}

/// A character a file or a user's name may go on with.
fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether a path starts at `at`: a drive's (`D:\`, `D:/`) or a share's
/// (`\\server`), not one of Windows' device paths (`\\?\`, `\\.\`).
fn starts_path(chars: &[char], at: usize, before: Option<char>) -> bool {
    let c = |k: usize| chars.get(at + k).copied();
    if c(0).is_some_and(|d| d.is_ascii_alphabetic())
        && c(1) == Some(':')
        && c(2).is_some_and(is_separator)
    {
        return true;
    }
    c(0) == Some('\\')
        && c(1) == Some('\\')
        && !matches!(c(2), Some('?' | '.' | '\\') | None)
        && before.is_none_or(|b| b.is_whitespace() || matches!(b, '"' | '\'' | '=' | '(' | '['))
}

/// Where a path that starts at `at` ends: at the line's end, a quote, a
/// character no path holds, or a separator a sentence goes on after
/// (`: `, `, `, `; `).
fn path_end(chars: &[char], at: usize) -> usize {
    let mut i = at;
    while let Some(&c) = chars.get(i) {
        if matches!(
            c,
            '\n' | '\r' | '\t' | '"' | '\'' | '`' | '<' | '>' | '|' | '*' | '?'
        ) {
            break;
        }
        if matches!(c, ':' | ',' | ';') && chars.get(i + 1) == Some(&' ') {
            break;
        }
        i += 1;
    }
    i
}

/// Where a report's parts are read from.
pub struct Sources {
    /// The data folder: the logs and the settings.
    pub data: Option<PathBuf>,
    /// The crash folder ([`vanta_core::crash::dir`]).
    pub crash: Option<PathBuf>,
    pub windows: caps::Windows,
    /// The microphone's sound through VANTA ([`crate::microphone::figures`]).
    pub microphone: Option<serde_json::Value>,
}

impl Sources {
    /// This copy's.
    pub fn here() -> Self {
        let data = vanta_core::paths::data_dir();
        Self {
            microphone: data.as_deref().and_then(crate::microphone::figures),
            data,
            crash: vanta_core::crash::dir(),
            windows: caps::Windows::this().clone(),
        }
    }
}

/// The settings without what says where the person is and what they have: the
/// weather's place (their town, to a kilometre) and the camera's address.
/// None when they are not settings.
fn without_places(text: &str) -> Option<String> {
    let mut all: serde_json::Value = serde_json::from_str(text).ok()?;
    let settings = all.as_object_mut()?;
    settings.remove("captureWebcamLink");
    if let Some(weather) = settings.get_mut("weather").and_then(|w| w.as_object_mut()) {
        weather.remove("place");
    }
    serde_json::to_string_pretty(&all).ok()
}

/// The report's files, by their name in the zip, each as `personal`
/// leaves it.
pub fn files(sources: &Sources, personal: &Personal) -> Vec<(String, String)> {
    let read = |p: &Path| {
        std::fs::read(p)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    };
    let mut files = Vec::new();
    if let Some(data) = &sources.data {
        for (name, path) in [
            ("vanta-debug.log", vanta_core::debug::debug_log_path(data)),
            (
                "vanta-debug-prev.log",
                vanta_core::debug::previous_log_path(data),
            ),
            (
                "vanta-settings.json",
                vanta_core::settings::settings_path(data),
            ),
        ] {
            let text = read(&path).and_then(|text| match name {
                "vanta-settings.json" => without_places(&text),
                _ => Some(text),
            });
            if let Some(text) = text {
                files.push((name.to_owned(), text));
            }
        }
    }
    if let Some(crash) = &sources.crash {
        let mut logs: Vec<PathBuf> = std::fs::read_dir(crash)
            .map(|d| {
                d.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|x| x == "log"))
                    .collect()
            })
            .unwrap_or_default();
        logs.sort();
        for path in logs {
            if let (Some(name), Some(text)) = (path.file_name(), read(&path)) {
                files.push((format!("crash/{}", name.to_string_lossy()), text));
            }
        }
    }
    let mut table = serde_json::to_value(caps::table(&sources.windows)).unwrap_or_default();
    if let Some(table) = table.as_object_mut() {
        table.insert("vanta".to_owned(), env!("CARGO_PKG_VERSION").into());
        if let Some(microphone) = &sources.microphone {
            table.insert("microphone".to_owned(), microphone.clone());
        }
    }
    files.push((
        "capabilities.json".to_owned(),
        serde_json::to_string_pretty(&table).unwrap_or_default(),
    ));
    files
        .into_iter()
        .map(|(name, text)| (personal.redact(&name), personal.redact(&text)))
        .collect()
}

/// Writes the report into `to`, whole or not at all.
pub fn write(to: &Path, sources: &Sources, personal: &Personal) -> std::io::Result<()> {
    use zip::write::SimpleFileOptions;
    let zip = |e: zip::result::ZipError| std::io::Error::other(e.to_string());
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, text) in files(sources, personal) {
        writer.start_file(name, options).map_err(zip)?;
        writer.write_all(text.as_bytes())?;
    }
    let bytes = writer.finish().map_err(zip)?.into_inner();
    vanta_core::settings::write_whole(to, &bytes)
}

/// The report's name for one made at `when`.
pub fn file_name(when: chrono::DateTime<chrono::Local>) -> String {
    format!("vanta-report-{}.zip", when.format("%Y%m%d-%H%M%S"))
}

/// Where the save dialog opens: Downloads, else the desktop (0.1.0's
/// choice: where a file to attach is looked for).
pub(crate) fn start_folder() -> Option<PathBuf> {
    let profile = PathBuf::from(std::env::var_os("USERPROFILE")?);
    ["Downloads", "Desktop"]
        .iter()
        .map(|name| profile.join(name))
        .find(|folder| folder.is_dir())
}

/// Shows a file in its folder, or a folder (tests: a stand-in).
pub type Shower = std::sync::Arc<dyn Fn(&Path) + Send + Sync>;

static SHOWER: std::sync::Mutex<Option<Shower>> = std::sync::Mutex::new(None);

/// Tests: what shows the logs and the reports in place of Explorer (none:
/// Explorer).
pub fn use_shower(f: Option<Shower>) {
    *SHOWER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = f;
}

fn stand_in(path: &Path) -> bool {
    let f = SHOWER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    f.map(|f| f(path)).is_some()
}

/// "Logs": the log in its folder; the folder alone while there is none.
pub fn show_logs() {
    let Some(data) = vanta_core::paths::data_dir() else {
        return;
    };
    let log = vanta_core::debug::debug_log_path(&data);
    if log.is_file() {
        show_in_explorer(&log);
    } else {
        show_folder(&data);
    }
}

/// Opens the folder `dir` in Explorer.
pub(crate) fn show_folder(dir: &Path) {
    if stand_in(dir) {
        return;
    }
    let _ = std::process::Command::new(vanta_core::tweaks::system_tool("explorer.exe"))
        .arg(dir)
        .spawn();
}

/// Opens `file` with the program Windows opens its kind with.
pub(crate) fn open_file(file: &Path) {
    if stand_in(file) {
        return;
    }
    open(&file.to_string_lossy());
}

/// Opens a page in the user's browser, a page of Windows' Settings or a file.
pub(crate) fn open(what: &str) {
    let told = |r: windows::core::Result<()>| crate::log::failed("open", r);
    crate::log::failed(
        "open",
        vanta_shell::launcher::open_aside(what.to_owned(), told),
    );
}

/// Opens Explorer with `file` selected. Explorer reads its own command line
/// (`/select,`) and ends a name at a comma unless it is in quotes, which a
/// [`std::process::Command`]'s argument is only where it has a space: the
/// quotes are written here.
pub(crate) fn show_in_explorer(file: &Path) {
    use std::os::windows::process::CommandExt;
    if stand_in(file) {
        return;
    }
    let _ = std::process::Command::new(vanta_core::tweaks::system_tool("explorer.exe"))
        .raw_arg(select_words(file))
        .spawn();
}

/// What asks Explorer to select `file`; a name has no quotes in it.
fn select_words(file: &Path) -> String {
    format!("/select,\"{}\"", file.display())
}

/// Whether a report is being exported: a second press waits for it.
static EXPORTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// "Export report": asks where, writes the report there and shows it in
/// Explorer, on a thread of its own; a report that cannot be written is
/// said in a toast.
pub fn export() {
    use std::sync::atomic::Ordering;
    if EXPORTING.swap(true, Ordering::SeqCst) {
        return;
    }
    let owner = crate::file_dialog::Owner::clicked();
    std::thread::spawn(move || {
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) {
                EXPORTING.store(false, Ordering::SeqCst);
            }
        }
        let _done = Done;
        let to = crate::file_dialog::over(owner, |d| {
            let mut d = d.set_file_name(file_name(chrono::Local::now())).add_filter(
                crate::file_dialog::kind(crate::i18n::tr("Zip file")),
                &["zip"],
            );
            if let Some(folder) = start_folder() {
                d = d.set_directory(folder);
            }
            d.save_file()
        });
        let Some(to) = to else {
            return;
        };
        match write(&to, &Sources::here(), &Personal::from_env()) {
            Ok(()) => {
                crate::log::info("a report was exported");
                show_in_explorer(&to);
            }
            Err(e) => {
                crate::log::error("the report was not saved", &e);
                crate::home::toasts::say(
                    crate::i18n::tr("The report was not saved"),
                    &e.to_string(),
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_with_a_comma_in_its_name_is_shown_whole() {
        let file = Path::new("D:/Videos/Ride, the game/Ride, 1.mp4");
        let words = select_words(file);
        assert_eq!(words, "/select,\"D:/Videos/Ride, the game/Ride, 1.mp4\"");
    }

    fn fake() -> Personal {
        Personal::from_vars(|name| {
            Some(
                match name {
                    "USERPROFILE" => r"C:\Users\Fake.Person",
                    "APPDATA" => r"C:\Users\Fake.Person\AppData\Roaming",
                    "LOCALAPPDATA" => r"C:\Users\Fake.Person\AppData\Local",
                    "TEMP" | "TMP" => r"C:\Users\Fake.Person\AppData\Local\Temp",
                    "OneDrive" => r"C:\Users\Fake.Person\OneDrive - Fake Co",
                    "SystemRoot" => r"C:\WINDOWS",
                    "ProgramFiles" => r"C:\Program Files",
                    "ProgramFiles(x86)" => r"C:\Program Files (x86)",
                    "ProgramData" => r"C:\ProgramData",
                    "PUBLIC" => r"C:\Users\Public",
                    "USERNAME" => "fperson",
                    "COMPUTERNAME" => "FAKE-PC",
                    "USERDOMAIN" => "FAKE-PC",
                    _ => return None,
                }
                .to_owned(),
            )
        })
    }

    #[test]
    fn paths_start_with_their_folder_and_others_are_left_out() {
        let p = fake();
        let cases = [
            (
                r"wrote C:\Users\Fake.Person\AppData\Roaming\com.vanta.app\vanta-settings.json",
                r"wrote %APPDATA%\com.vanta.app\vanta-settings.json",
            ),
            (
                r#""path": "c:\\users\\fake.person\\Videos\\clip.mp4""#,
                r#""path": "%USERPROFILE%\\Videos\\clip.mp4""#,
            ),
            ("C:/Users/Fake.Person/AppData/Local/Temp/x", "%TEMP%/x"),
            (
                r"read D:\Games\Some Game\game.exe: Access is denied.",
                "read <path>: Access is denied.",
            ),
            (r"\\?\C:\Users\Other One\x", r"\\?\<path>"),
            (r"share \\FILES\home\x, then", "share <path>, then"),
            (
                r"C:\Program Files (x86)\Steam\steam.exe",
                r"%ProgramFiles(x86)%\Steam\steam.exe",
            ),
            (
                r"C:\WINDOWS\System32\cmd.exe",
                r"%SystemRoot%\System32\cmd.exe",
            ),
            (r"\\.\pipe\vanta", r"\\.\pipe\vanta"),
            // The profile's name, and one that only starts like it.
            (r"C:\Users\Fake.Personal\x", "<path>"),
        ];
        for (text, redacted) in cases {
            assert_eq!(p.redact(text), redacted, "{text}");
        }
    }

    #[test]
    fn names_are_left_out_as_words() {
        let p = fake();
        assert_eq!(
            p.redact("fperson signed in on FAKE-PC (Fake.Person); fpersons"),
            "<user> signed in on <computer> (<user>); fpersons"
        );
    }

    /// A data folder and a crash folder in `root` whose files hold the fake
    /// profile's paths and names in every form.
    fn fixture(root: &Path) -> (PathBuf, PathBuf) {
        let data = root.join("data");
        let crash = data.join("crash");
        std::fs::create_dir_all(&crash).unwrap();
        let lines = [
            r"[2026-12-13 10:00:00] [INFO]    fperson started VANTA on FAKE-PC",
            r"[2026-12-13 10:00:01] [ERROR]   settings: C:\Users\Fake.Person\AppData\Roaming\x.json: denied",
            r#"[2026-12-13 10:00:02] [WARNING] capture: "D:\\Captures\\Fake.Person\\a.mp4""#,
            r"[2026-12-13 10:00:03] [INFO]    C:/USERS/FAKE.PERSON/OneDrive - Fake Co/a.txt",
        ];
        std::fs::write(data.join("vanta-debug.log"), lines.join("\n")).unwrap();
        std::fs::write(data.join("vanta-debug-prev.log"), lines[1]).unwrap();
        let settings = serde_json::json!({
            "language": "ar",
            "capture_folder": r"C:\Users\Fake.Person\Videos\VANTA",
            "games": { r"D:\Games\Fake.Person\game.exe": "fast" },
            "captureWebcamLink": r"\\?\usb#vid_0000&pid_0000#fakecamera",
            "weather": {
                "enabled": true,
                "place": {
                    "name": "Faketown",
                    "region": "Fakeland",
                    "latitude": 12.34,
                    "longitude": 56.78,
                    "mine": true,
                },
            },
        });
        std::fs::write(
            data.join("vanta-settings.json"),
            serde_json::to_string_pretty(&settings).unwrap(),
        )
        .unwrap();
        std::fs::write(
            crash.join("vanta-20261213-100000-1.log"),
            format!("VANTA: panicked\n\n{}", lines[2]),
        )
        .unwrap();
        std::fs::write(crash.join("vanta-20261213-100000-1.dmp"), b"MDMP").unwrap();
        (data, crash)
    }

    /// That the report in `to` holds what [`fixture`] wrote, made from a
    /// Windows of `build`, and no name or personal path.
    fn check(to: &Path, build: u32) {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(to).unwrap()).unwrap();
        let mut names = Vec::new();
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).unwrap();
            let name = file.name().unwrap().into_owned();
            names.push(name.clone());
            let mut text = String::new();
            std::io::Read::read_to_string(&mut file, &mut text).unwrap();
            let lower = text.to_lowercase();
            for personal in [
                "fake.person",
                "fperson",
                "fake-pc",
                "fake co",
                r":\users",
                ":/users",
                r":\\users",
                r":\games",
                r":\\games",
                r":\captures",
                r":\\captures",
                "faketown",
                "fakeland",
                "latitude",
                "12.34",
                "56.78",
                "fakecamera",
            ] {
                assert!(!lower.contains(personal), "{personal} in {name}:\n{text}");
            }
            if name == "vanta-settings.json" {
                // Still JSON, and still says what is set.
                let json: serde_json::Value = serde_json::from_str(&text).unwrap();
                assert_eq!(json["language"], "ar");
                assert_eq!(json["weather"]["enabled"], true);
                assert_eq!(json["capture_folder"], r"%USERPROFILE%\Videos\VANTA");
            }
            if name == "capabilities.json" {
                let json: serde_json::Value = serde_json::from_str(&text).unwrap();
                assert_eq!(json["windows"]["build"], build);
                assert_eq!(json["vanta"], env!("CARGO_PKG_VERSION"));
            }
        }
        assert_eq!(
            names,
            [
                "vanta-debug.log",
                "vanta-debug-prev.log",
                "vanta-settings.json",
                "crash/vanta-20261213-100000-1.log",
                "capabilities.json"
            ]
        );
    }

    /// The report's done-when (`03` F4.3), with the fake profile given.
    #[test]
    fn a_report_holds_no_name_or_personal_path() {
        let root = std::env::temp_dir().join(format!("vanta-report-{}", std::process::id()));
        let (data, crash) = fixture(&root);
        let sources = Sources {
            data: Some(data),
            crash: Some(crash),
            windows: caps::Windows {
                build: 26100,
                revision: 1,
                version: "24H2".into(),
                edition: "Core".into(),
            },
            microphone: Some(serde_json::json!([{ "missed": 3 }])),
        };
        let all = files(&sources, &fake());
        let table = all.iter().find(|(name, _)| name == "capabilities.json");
        let table: serde_json::Value = serde_json::from_str(&table.unwrap().1).unwrap();
        assert_eq!(table["microphone"][0]["missed"], 3);
        let to = root.join("report.zip");
        write(&to, &sources, &fake()).unwrap();
        check(&to, 26100);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The same as the app makes it: a process whose environment names
    /// the fake profile (its folders, user and PC) and whose data folder
    /// is the fixture's ([`stand_in`]).
    #[test]
    fn a_report_made_under_a_fake_profile_holds_none_of_it() {
        let root = std::env::temp_dir().join(format!("vanta-report-env-{}", std::process::id()));
        let (data, _) = fixture(&root);
        let to = root.join("report.zip");
        let profile = r"C:\Users\Fake.Person";
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["report::tests::stand_in", "--exact", "--ignored", "--quiet"])
            .env("VANTA_DATA_DIR", &data)
            .env("VANTA_REPORT_TO", &to)
            .env("USERPROFILE", profile)
            .env("APPDATA", format!(r"{profile}\AppData\Roaming"))
            .env("LOCALAPPDATA", format!(r"{profile}\AppData\Local"))
            .env("TEMP", format!(r"{profile}\AppData\Local\Temp"))
            .env("TMP", format!(r"{profile}\AppData\Local\Temp"))
            .env("OneDrive", format!(r"{profile}\OneDrive - Fake Co"))
            .env("USERNAME", "fperson")
            .env("COMPUTERNAME", "FAKE-PC")
            .env("USERDOMAIN", "FAKE-PC")
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        check(&to, caps::Windows::this().build);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Run by [`a_report_made_under_a_fake_profile_holds_none_of_it`]:
    /// the report of this copy, written as "Export report" writes it.
    #[test]
    #[ignore = "run by a_report_made_under_a_fake_profile_holds_none_of_it"]
    fn stand_in() {
        let to = std::env::var_os("VANTA_REPORT_TO").expect("VANTA_REPORT_TO");
        write(Path::new(&to), &Sources::here(), &Personal::from_env()).unwrap();
    }

    /// What cannot be read cannot be cleaned either: it is left out.
    #[test]
    fn settings_that_do_not_read_stay_out_of_the_report() {
        assert_eq!(without_places(r#"{"weather":{"place":{"name":"Fake"#), None);
        assert_eq!(without_places("[1]"), None);
        assert!(without_places(r#"{"weather":null}"#).is_some());
    }

    #[test]
    fn the_name_says_when() {
        use chrono::TimeZone;
        let when = chrono::Local
            .with_ymd_and_hms(2026, 12, 13, 9, 8, 7)
            .unwrap();
        assert_eq!(file_name(when), "vanta-report-20261213-090807.zip");
    }
}
