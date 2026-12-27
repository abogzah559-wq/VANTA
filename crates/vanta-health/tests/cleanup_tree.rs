//! Cleanup on a fake computer (`07` P7's done-when): every place of every
//! row filled with what goes and what stays, links inside pointing out,
//! and nothing outside the places touched.

#![cfg(windows)]

use std::fs::{self, File, FileTimes};
use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use vanta_health::cleanup::{self, clean_all, measure_all, Places, What};

const DAY: Duration = Duration::from_secs(24 * 3600);

/// A folder of its own under the temporary folder, gone after.
struct Tree(PathBuf);

impl Tree {
    fn new(name: &str) -> Tree {
        let root = std::env::temp_dir().join(format!("vanta-clean-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Tree(root)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        // Links first, so nothing is followed out of the tree.
        let _ = std::process::Command::new("cmd")
            .args(["/c", "rmdir", "/s", "/q"])
            .arg(&self.0)
            .status();
    }
}

/// A file of `len` bytes, last touched `age` ago.
fn file(path: &Path, len: usize, age: Duration) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![7u8; len]).unwrap();
    let then = SystemTime::now() - age;
    let f = File::options().write(true).open(path).unwrap();
    f.set_times(
        FileTimes::new()
            .set_accessed(then)
            .set_modified(then)
            .set_created(then),
    )
    .unwrap();
    path.to_path_buf()
}

/// A folder last touched `age` ago.
fn aged_dir(path: &Path, age: Duration) {
    fs::create_dir_all(path).unwrap();
    let then = SystemTime::now() - age;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let f = File::options()
        .write(true)
        .custom_flags(BACKUP_SEMANTICS)
        .open(path)
        .unwrap();
    f.set_times(
        FileTimes::new()
            .set_accessed(then)
            .set_modified(then)
            .set_created(then),
    )
    .unwrap();
}

/// A junction at `link` to `target` (no rights needed).
fn junction(link: &Path, target: &Path) {
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let ok = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "junction {link:?}");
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

/// Every file under `root`, links not followed.
fn files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).unwrap().flatten() {
            let t = e.file_type().unwrap();
            if t.is_dir() && !t.is_symlink() {
                stack.push(e.path());
            } else {
                out.push(e.path());
            }
        }
    }
    out.sort();
    out
}

#[test]
fn only_what_the_rules_take_goes_and_nothing_outside() {
    let tree = Tree::new("all");
    let root = &tree.0;
    let p = places(root);
    let old = 30 * DAY;
    let now = Duration::ZERO;
    let local = p.local.clone();

    // What stays, outside every place: reached only through links.
    let outside = root.join("outside");
    let kept_outside = [
        file(&outside.join("photo.jpg"), 500, old),
        file(&outside.join("deep").join("notes.txt"), 300, old),
    ];

    // Temporary files: a week untouched goes; new stays; links out
    // removed themselves.
    let temp = local.join("Temp");
    let gone_temp = [
        file(&temp.join("old.tmp"), 1000, old),
        file(&temp.join("setup").join("old2.tmp"), 2000, old),
    ];
    let new_temp = file(&temp.join("new.tmp"), 100, now);
    aged_dir(&temp.join("setup"), old);
    junction(&temp.join("away"), &outside);

    // Thumbnails: the databases in the folder itself, nothing else.
    let explorer = local.join("Microsoft").join("Windows").join("Explorer");
    let gone_thumbs = file(&explorer.join("thumbcache_256.db"), 4000, now);
    let kept_icons = file(&explorer.join("iconcache_256.db"), 400, now);
    let kept_below = file(&explorer.join("x").join("thumbcache_1.db"), 40, now);

    // Shader caches: everything, but through no link.
    let gone_shaders = [
        file(&local.join("D3DSCache").join("a").join("b.bin"), 800, now),
        file(
            &local.join("NVIDIA").join("DXCache").join("c.bin"),
            600,
            now,
        ),
    ];
    junction(&local.join("AMD").join("DxCache").join("away"), &outside);

    // Crash dumps: the person's; Windows' memory dump only by name.
    let gone_dumps = file(&local.join("CrashDumps").join("app.dmp"), 3000, now);
    let windows_dump = file(&p.windows.join("MEMORY.DMP"), 5000, now);
    let kept_windows = [
        file(&p.windows.join("system.ini"), 50, old),
        file(&p.windows.join("other.dmp"), 50, old),
        file(&p.windows.join("System32").join("kernel32.dll"), 50, old),
    ];
    let mini = file(&p.windows.join("Minidump").join("1.dmp"), 700, now);

    // Windows' temporary files and the update cache: the machine's.
    let windows_temp = file(&p.windows.join("Temp").join("old.log"), 900, old);
    let update = file(
        &p.windows
            .join("SoftwareDistribution")
            .join("Download")
            .join("kb.cab"),
        6000,
        now,
    );
    let kept_update = file(
        &p.windows
            .join("SoftwareDistribution")
            .join("DataStore")
            .join("DataStore.edb"),
        60,
        old,
    );

    // The replay: an ended run's pieces; this run's and other files stay.
    let replay = &p.replay[0];
    let gone_replay = file(&replay.join("replay-4294967292-3.bin"), 1500, now);
    let kept_replay = [
        file(
            &replay.join(format!("replay-{}-1.bin", std::process::id())),
            10,
            now,
        ),
        file(&replay.join("clip.mp4"), 10, now),
    ];

    // Downloads: what is older than its days.
    let gone_download = file(&p.downloads.join("old.zip"), 2500, 90 * DAY);
    let kept_download = file(&p.downloads.join("new.zip"), 250, 10 * DAY);

    // The old Windows, whole, with a link back into the live profile.
    let windows_old = root.join("Windows.old");
    file(&windows_old.join("Windows").join("explorer.exe"), 1200, old);
    junction(
        &windows_old.join("Users").join("Documents and Settings"),
        &p.profile,
    );

    // What the person may clean without rights.
    let mine = [
        What::Temp,
        What::Thumbnails,
        What::ShaderCaches,
        What::CrashDumps,
        What::Replay,
        What::Downloads,
    ];
    let t = SystemTime::now();
    // The person's part of each row (a row's size also counts the
    // machine's, which the elevated task cleans).
    let predicted: u64 = mine
        .iter()
        .flat_map(|w| cleanup::spots(*w, &p, 60))
        .filter(|s| !s.machine)
        .map(|s| cleanup::measure(&s, &p, t).bytes)
        .sum();
    assert_eq!(
        measure_all(What::CrashDumps, &p, 60, t).bytes,
        3000 + 5000 + 700,
        "a row counts the machine's part too"
    );
    let freed: u64 = mine
        .iter()
        .map(|w| clean_all(*w, &p, 60, false, t).bytes)
        .sum();
    assert_eq!(
        predicted,
        1000 + 2000 + 4000 + 800 + 600 + 3000 + 1500 + 2500,
        "what each row said it holds"
    );
    assert_eq!(freed, predicted, "freed what it predicted");

    for f in gone_temp.iter().chain(&gone_shaders).chain([
        &gone_thumbs,
        &gone_dumps,
        &gone_replay,
        &gone_download,
    ]) {
        assert!(!f.exists(), "{f:?} went");
    }
    for f in kept_outside
        .iter()
        .chain(&kept_windows)
        .chain(&kept_replay)
        .chain([
            &new_temp,
            &kept_icons,
            &kept_below,
            &kept_download,
            &windows_dump,
            &mini,
            &windows_temp,
            &update,
            &kept_update,
        ])
    {
        assert!(f.exists(), "{f:?} stayed");
    }
    // What the links pointed at is whole. The shader cache's link went
    // (everything there goes); the temporary folder's is new and stays,
    // unfollowed.
    assert!(!local.join("AMD").join("DxCache").join("away").exists());
    assert!(fs::symlink_metadata(temp.join("away")).is_ok());
    // The old folder untouched for a week went once emptied; the places
    // themselves stay.
    assert!(!temp.join("setup").exists());
    assert!(temp.is_dir() && local.join("D3DSCache").is_dir());

    // The machine's part (the elevated task's), on the same tree.
    let theirs = [
        What::WindowsTemp,
        What::UpdateCache,
        What::CrashDumps,
        What::WindowsOld,
    ];
    let freed: u64 = theirs
        .iter()
        .map(|w| clean_all(*w, &p, 60, true, t).bytes)
        .sum();
    assert_eq!(freed, 900 + 6000 + 5000 + 700 + 1200);
    for f in [&windows_temp, &update, &windows_dump, &mini] {
        assert!(!f.exists(), "{f:?} went");
    }
    assert!(!windows_old.exists(), "the old Windows went whole");
    for f in kept_outside
        .iter()
        .chain(&kept_windows)
        .chain([&kept_update])
    {
        assert!(f.exists(), "{f:?} stayed");
    }
    // The live profile the old Windows' link pointed at is whole.
    assert!(kept_download.exists() && new_temp.exists());
}

#[test]
fn a_place_that_is_a_link_is_left_alone() {
    let tree = Tree::new("link");
    let root = &tree.0;
    let p = places(root);
    let elsewhere = root.join("elsewhere");
    let precious = file(&elsewhere.join("thesis.docx"), 100, 30 * DAY);
    // The temporary folder made a link to somewhere else.
    junction(&p.local.join("Temp"), &elsewhere);
    let t = SystemTime::now();
    assert_eq!(measure_all(What::Temp, &p, 60, t), cleanup::Size::default());
    assert_eq!(
        clean_all(What::Temp, &p, 60, false, t),
        cleanup::Removed::default()
    );
    assert!(precious.exists());
}

#[test]
fn downloads_moved_onto_the_profile_are_left_alone() {
    let tree = Tree::new("profile");
    let root = &tree.0;
    let mut p = places(root);
    let precious = file(&p.profile.join("Documents").join("old.txt"), 100, 400 * DAY);
    p.downloads = p.profile.clone();
    let t = SystemTime::now();
    assert_eq!(measure_all(What::Downloads, &p, 1, t).bytes, 0);
    assert_eq!(clean_all(What::Downloads, &p, 1, false, t).files, 0);
    assert!(precious.exists());
    assert!(files(root).contains(&precious));
}

#[test]
fn a_file_held_open_is_in_use_and_not_counted() {
    let tree = Tree::new("held");
    let p = places(&tree.0);
    let held = file(
        &p.local.join("D3DSCache").join("held.bin"),
        100,
        Duration::ZERO,
    );
    file(
        &p.local.join("D3DSCache").join("free.bin"),
        10,
        Duration::ZERO,
    );
    // Held without leave to delete, as a running program holds its files.
    const SHARE_READ: u32 = 1;
    let _hold = File::options()
        .read(true)
        .share_mode(SHARE_READ)
        .open(&held)
        .unwrap();
    let t = SystemTime::now();
    assert_eq!(measure_all(What::ShaderCaches, &p, 60, t).bytes, 10);
    let removed = clean_all(What::ShaderCaches, &p, 60, false, t);
    assert_eq!((removed.bytes, removed.left), (10, 1));
    assert!(held.exists());
}

#[test]
fn browsers_caches_are_their_profiles_own() {
    let tree = Tree::new("browsers");
    let p = places(&tree.0);
    let edge = p.local.join("Microsoft").join("Edge").join("User Data");
    file(
        &edge.join("Default").join("Preferences"),
        10,
        Duration::ZERO,
    );
    let cache = file(
        &edge
            .join("Default")
            .join("Cache")
            .join("Cache_Data")
            .join("f_1"),
        900,
        Duration::ZERO,
    );
    let gpu = file(
        &edge.join("Default").join("GPUCache").join("data_0"),
        90,
        Duration::ZERO,
    );
    let history = file(&edge.join("Default").join("History"), 9, Duration::ZERO);
    // Not a profile: no Preferences.
    let crash = file(
        &edge.join("Crashpad").join("Cache").join("x"),
        9,
        Duration::ZERO,
    );
    let fox = p
        .local
        .join("Mozilla")
        .join(r"Firefox\Profiles")
        .join("ab.default");
    let fox_cache = file(
        &fox.join("cache2").join("entries").join("E1"),
        700,
        Duration::ZERO,
    );
    let t = SystemTime::now();
    use vanta_health::cleanup::Browser;
    assert!(cleanup::has_browser(Browser::Edge, &p));
    assert!(!cleanup::has_browser(Browser::Chrome, &p));
    assert_eq!(
        measure_all(What::Browser(Browser::Edge), &p, 60, t).bytes,
        990
    );
    assert_eq!(
        clean_all(What::Browser(Browser::Edge), &p, 60, false, t).bytes,
        990
    );
    assert_eq!(
        clean_all(What::Browser(Browser::Firefox), &p, 60, false, t).bytes,
        700
    );
    assert!(!cache.exists() && !gpu.exists() && !fox_cache.exists());
    assert!(history.exists() && crash.exists());
}
