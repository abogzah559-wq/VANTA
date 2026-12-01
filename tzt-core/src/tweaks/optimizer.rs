//! The Game Optimizer's three steps, as the classic optimizer script does
//! them: 1 a deep clean, 2 the clean plus settings for games, 3 those
//! settings back. The settings are the Tweaks list's own (one owner per
//! setting), so step 3 puts back what was there before step 2.
//!
//! Runs in the elevated helper; progress goes to a small text file the app
//! reads ("phase|files").

use std::path::{Path, PathBuf};

/// The tweaks step 2 turns on and step 3 turns off.
pub const GAME_TWEAKS: [&str; 5] = [
    "power_ultimate",
    "game_mode_on",
    "sysmain_off",
    "search_index_off",
    "game_dvr_off",
];

struct Progress<'a> {
    file: &'a Path,
    phase: &'static str,
    count: u64,
    last: std::time::Instant,
}

impl Progress<'_> {
    fn set(&mut self, phase: &'static str) {
        self.phase = phase;
        self.write();
    }

    fn tick(&mut self) {
        self.count += 1;
        if self.last.elapsed().as_millis() > 300 {
            self.write();
        }
    }

    fn write(&mut self) {
        self.last = std::time::Instant::now();
        let _ = std::fs::write(self.file, format!("{}|{}", self.phase, self.count));
    }
}

/// Deletes what's inside `dir` (the folder itself stays).
fn empty_dir(dir: &Path, p: &mut Progress<'_>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let r = if is_dir {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        if r.is_ok() {
            p.tick();
        }
    }
}

/// The folders whose `.log` files are cleared: the temporary folders and
/// the places Windows and crash reports keep logs — not the whole drive,
/// so no program's own records are lost.
fn log_folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let windir = env_path("SystemRoot").unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    out.push(windir.join("Temp"));
    out.push(windir.join("Logs"));
    out.push(windir.join("Panther"));
    out.push(windir.join(r"SoftwareDistribution\DataStore\Logs"));
    if let Some(t) = env_path("TEMP") {
        out.push(t);
    }
    if let Some(local) = env_path("LOCALAPPDATA") {
        out.push(local.join("CrashDumps"));
        out.push(local.join(r"Microsoft\Windows\WER"));
    }
    if let Some(data) = env_path("ProgramData") {
        out.push(data.join(r"Microsoft\Windows\WER"));
        out.push(data.join(r"NVIDIA Corporation\NvTelemetry"));
    }
    out
}

/// Every `.log` file under `root`, deleted as it is found. Links and
/// junctions are not followed (no loops, nothing outside the folder).
fn delete_logs(root: &Path, p: &mut Progress<'_>) {
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_symlink() {
                continue;
            }
            let path = e.path();
            if kind.is_dir() {
                stack.push(path);
            } else if path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("log"))
                && std::fs::remove_file(&path).is_ok()
            {
                p.tick();
            }
        }
    }
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from)
}

/// Step 1: the deep clean.
pub fn deep_clean(progress_file: &Path) {
    let mut p = Progress {
        file: progress_file,
        phase: "temp",
        count: 0,
        last: std::time::Instant::now(),
    };
    p.set("temp");
    if let Some(t) = env_path("TEMP") {
        empty_dir(&t, &mut p);
    }
    let windir = env_path("SystemRoot").unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    empty_dir(&windir.join("Temp"), &mut p);
    p.set("prefetch");
    empty_dir(&windir.join("Prefetch"), &mut p);
    p.set("gpu");
    if let Some(local) = env_path("LOCALAPPDATA") {
        empty_dir(&local.join(r"NVIDIA\DXCache"), &mut p);
        empty_dir(&local.join(r"NVIDIA\GLCache"), &mut p);
    }
    p.set("logs");
    for folder in log_folders() {
        delete_logs(&folder, &mut p);
    }
    p.set("icons");
    rebuild_icon_cache();
    p.set("done");
}

/// Restarts Explorer with its icon cache deleted, so desktop icons are
/// drawn afresh.
fn rebuild_icon_cache() {
    let _ = super::sys::run(&["taskkill", "/F", "/IM", "explorer.exe"]);
    std::thread::sleep(std::time::Duration::from_millis(600));
    // The cache is deleted while Explorer is down; Windows starts it again.
    if let Some(local) = env_path("LOCALAPPDATA") {
        let _ = std::fs::remove_file(local.join("IconCache.db"));
        if let Ok(entries) = std::fs::read_dir(local.join(r"Microsoft\Windows\Explorer")) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_lowercase();
                if name.starts_with("iconcache") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    super::wait_for_explorer();
}

/// Windows Defender's real-time protection on, as the optimizer leaves it.
fn defender_on() -> Vec<String> {
    let mut failed = Vec::new();
    if let Err(e) = super::sys::run(&["sc.exe", "config", "WinDefend", "start=", "auto"]) {
        failed.push(format!("defender: {e}"));
    }
    let _ = super::sys::run(&["sc.exe", "start", "WinDefend"]);
    let _ = super::sys::run(&[
        "powershell",
        "-NoProfile",
        "-Command",
        "Set-MpPreference -DisableRealtimeMonitoring $false; Set-MpPreference -DisableIOAVProtection $false",
    ]);
    failed
}

/// Runs step 1, 2 or 3; returns what failed.
pub fn run_step(dir: &Path, step: u8, progress_file: &Path) -> Vec<String> {
    let on = |v: bool| {
        GAME_TWEAKS
            .iter()
            .map(|id| ((*id).to_owned(), v))
            .collect::<Vec<_>>()
    };
    match step {
        1 => {
            deep_clean(progress_file);
            Vec::new()
        }
        2 => {
            deep_clean(progress_file);
            let _ = std::fs::write(progress_file, "settings|0");
            let mut failed = super::apply(dir, &on(true));
            failed.extend(defender_on());
            let _ = std::fs::write(progress_file, "done|0");
            failed
        }
        3 => {
            let _ = std::fs::write(progress_file, "settings|0");
            // Game Mode stays as it was (the original script leaves it on).
            let back: Vec<(String, bool)> = on(false)
                .into_iter()
                .filter(|(id, _)| id != "game_mode_on")
                .collect();
            let failed = super::apply(dir, &back);
            let _ = std::fs::write(progress_file, "done|0");
            failed
        }
        _ => vec![format!("no step {step}")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_tweaks_are_in_the_list() {
        for id in GAME_TWEAKS {
            assert!(super::super::catalog::find(id).is_some(), "{id}");
        }
    }

    #[test]
    fn logs_are_deleted_and_others_kept() {
        let root = std::env::temp_dir().join(format!("logs-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/x.log"), "x").unwrap();
        std::fs::write(root.join("a/b/y.LOG"), "y").unwrap();
        std::fs::write(root.join("a/b/keep.txt"), "k").unwrap();
        let pf = root.join("p.txt");
        let mut p = Progress {
            file: &pf,
            phase: "logs",
            count: 0,
            last: std::time::Instant::now(),
        };
        delete_logs(&root.join("a"), &mut p);
        assert_eq!(p.count, 2);
        assert!(root.join("a/b/keep.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
