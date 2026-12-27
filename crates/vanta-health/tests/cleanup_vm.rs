//! Cleanup on a real Windows, the lab VM's (`07` P7's done-when: it frees
//! what it predicted, within 5 %). Ignored, and nothing without
//! `VANTA_VM=1` and `VANTA_VM_ELEVATED=1`: it fills the VM's own places
//! with files, measures, cleans and reads the drive's room before and
//! after. Elevated, since only an administrator may read how much of
//! Windows' reserve for temporary files is in use (`fsutil storagereserve`):
//! files there free no free space the drive shows, only reserve. The
//! machine's part runs as the elevated task does, with an old Windows of
//! its own made to belong to Windows' installer alone.

#![cfg(windows)]

use std::fs::{self, File, FileTimes};
use std::os::windows::fs::FileTimesExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use vanta_health::cleanup::{self, Places, What};

const MB: u64 = 1 << 20;
const DAY: Duration = Duration::from_secs(24 * 3600);

fn in_vm() -> bool {
    std::env::var("VANTA_VM").as_deref() == Ok("1")
        && std::env::var("VANTA_VM_ELEVATED").as_deref() == Ok("1")
}

/// The part of Windows' storage reserves not in use: room the drive does
/// not show as free. `fsutil` writes each reserve's guarantee and use.
fn reserve_unused(drive: &Path) -> u64 {
    let letter = drive.to_string_lossy().trim_end_matches('\\').to_owned();
    let out = std::process::Command::new("fsutil")
        .args(["storagereserve", "query", &letter])
        .output()
        .unwrap();
    assert!(out.status.success(), "fsutil needs an administrator");
    let text = String::from_utf8_lossy(&out.stdout);
    let hex = |line: &str| {
        let at = line.find("0x").unwrap() + 2;
        let digits: String = line[at..]
            .chars()
            .take_while(char::is_ascii_hexdigit)
            .collect();
        u64::from_str_radix(&digits, 16).unwrap()
    };
    let mut unused = 0;
    let mut guarantee = 0;
    for line in text.lines() {
        if line.contains("Space Guarantee") {
            guarantee = hex(line);
        } else if line.contains("Space Used") {
            unused += guarantee.saturating_sub(hex(line));
        }
    }
    unused
}

/// `n` files of `mb` megabytes under `dir`, last touched `age` ago.
fn seed(dir: &Path, n: usize, mb: u64, age: Duration) -> u64 {
    fs::create_dir_all(dir).unwrap();
    let then = SystemTime::now() - age;
    for i in 0..n {
        let path = dir.join(format!("vanta-seed-{i}.bin"));
        // Not zeros: nothing a file system could keep in less room.
        let bytes: Vec<u8> = (0..mb * MB)
            .map(|b| (b.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        fs::write(&path, bytes).unwrap();
        let f = File::options().write(true).open(&path).unwrap();
        f.set_times(
            FileTimes::new()
                .set_accessed(then)
                .set_modified(then)
                .set_created(then),
        )
        .unwrap();
    }
    n as u64 * mb * MB
}

/// The drive's room: what it shows as free, and its reserves' unused part.
fn free(p: &Places) -> u64 {
    cleanup::free_space(&p.system_drive).unwrap() + reserve_unused(&p.system_drive)
}

/// What the rows' places of one side (the person's, or the machine's)
/// hold that can go.
fn can_go(whats: &[What], p: &Places, machine: bool, t: SystemTime) -> u64 {
    whats
        .iter()
        .flat_map(|w| cleanup::spots(*w, p, 60))
        .filter(|s| s.machine == machine)
        .map(|s| cleanup::measure(&s, p, t).bytes)
        .sum()
}

fn within(a: u64, b: u64, part: f64) -> bool {
    (a as f64 - b as f64).abs() <= b as f64 * part
}

/// What the drive freed, once it has settled: a file deleted while
/// another program holds it (the antivirus reading what was just written)
/// gives its room back only when that program lets go.
fn freed_after(p: &Places, before: u64) -> u64 {
    let mut last = free(p);
    let mut same = 0;
    for _ in 0..60 {
        std::thread::sleep(Duration::from_secs(2));
        let now = free(p);
        same = if now.abs_diff(last) < MB { same + 1 } else { 0 };
        last = now;
        if same == 3 {
            break;
        }
    }
    last.saturating_sub(before)
}

/// The drive's free space once what was just written has settled.
fn settled_free(p: &Places) -> u64 {
    freed_after(p, 0)
}

#[test]
#[ignore = "the lab VM only, elevated: VANTA_VM=1 VANTA_VM_ELEVATED=1"]
fn vm_the_persons_part_frees_what_it_predicted() {
    if !in_vm() {
        return;
    }
    let p = Places::here(Vec::new()).unwrap();
    let old = 30 * DAY;
    let seeded = seed(&p.local.join("Temp").join("vanta-seed"), 10, 15, old)
        + seed(
            &p.local.join("D3DSCache").join("vanta-seed"),
            5,
            10,
            Duration::ZERO,
        )
        + seed(&p.local.join("CrashDumps"), 2, 20, Duration::ZERO)
        + seed(&p.downloads.join("vanta-seed"), 2, 30, 90 * DAY);
    // A new download stays.
    let kept = seed(&p.downloads.join("vanta-new"), 1, 1, DAY);
    let whats = [
        What::Temp,
        What::ShaderCaches,
        What::CrashDumps,
        What::Thumbnails,
        What::Downloads,
    ];
    let t = SystemTime::now();
    let predicted = can_go(&whats, &p, false, t);
    let before = settled_free(&p);
    let removed: u64 = whats
        .iter()
        .map(|w| cleanup::clean_all(*w, &p, 60, false, t).bytes)
        .sum();
    let freed = freed_after(&p, before);
    // What the page says was freed: what the rows held before less what
    // they hold now.
    let said = predicted - can_go(&whats, &p, false, SystemTime::now());
    println!(
        "person: seeded {seeded} predicted {predicted} removed {removed} freed {freed} said {said}"
    );
    assert!(predicted >= seeded, "the seeded files are counted");
    assert!(
        within(removed, predicted, 0.05),
        "removed what it predicted"
    );
    assert!(
        within(freed, predicted, 0.05),
        "the drive freed what it predicted"
    );
    assert!(
        within(said, freed, 0.05),
        "the page says what the drive freed"
    );
    assert!(
        p.downloads
            .join("vanta-new")
            .join("vanta-seed-0.bin")
            .exists()
            && kept > 0
    );
    let _ = fs::remove_dir_all(p.downloads.join("vanta-new"));
}

/// `path` made to belong to Windows' installer alone: administrators may
/// not even look in, unless they use their backup and restore rights.
fn installer_only(path: &Path) {
    let run = |args: &[&str]| {
        let ok = std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "icacls {args:?}");
    };
    run(&[
        "/setowner",
        "NT SERVICE\\TrustedInstaller",
        "/T",
        "/C",
        "/Q",
    ]);
    run(&[
        "/inheritance:r",
        "/grant:r",
        "NT SERVICE\\TrustedInstaller:(OI)(CI)F",
        "/T",
        "/C",
        "/Q",
    ]);
}

#[test]
#[ignore = "the lab VM only, elevated: VANTA_VM=1 VANTA_VM_ELEVATED=1"]
fn vm_the_machines_part_frees_what_it_predicted() {
    if !in_vm() {
        return;
    }
    let p = Places::here(Vec::new()).unwrap();
    let old_windows = p.system_drive.join("Windows.old");
    assert!(
        !old_windows.exists(),
        "no old Windows of the VM's own is touched"
    );
    assert!(cleanup::take_rights(), "backup and restore rights");
    let old = 30 * DAY;
    let mini: PathBuf = p.windows.join("Minidump");
    fs::create_dir_all(&mini).unwrap();
    let seeded = seed(&p.windows.join("Temp").join("vanta-seed"), 5, 20, old)
        + seed(
            &p.windows
                .join("SoftwareDistribution")
                .join("Download")
                .join("vanta-seed"),
            4,
            25,
            Duration::ZERO,
        )
        + seed(&mini, 1, 30, Duration::ZERO)
        + seed(&old_windows.join("Windows").join("System32"), 3, 20, old);
    fs::rename(mini.join("vanta-seed-0.bin"), mini.join("vanta-seed.dmp")).unwrap();
    installer_only(&old_windows);
    let whats = [
        What::WindowsTemp,
        What::UpdateCache,
        What::CrashDumps,
        What::WindowsOld,
    ];
    let t = SystemTime::now();
    let predicted = can_go(&whats, &p, true, t);
    let before = settled_free(&p);
    let removed: u64 = whats
        .iter()
        .map(|w| cleanup::clean_all(*w, &p, 60, true, t).bytes)
        .sum();
    let freed = freed_after(&p, before);
    println!("machine: seeded {seeded} predicted {predicted} removed {removed} freed {freed}");
    assert!(predicted >= seeded, "the seeded files are counted");
    assert!(
        within(removed, predicted, 0.05),
        "removed what it predicted"
    );
    assert!(
        within(freed, predicted, 0.05),
        "the drive freed what it predicted"
    );
    assert!(!old_windows.exists(), "the old Windows went whole");
}
