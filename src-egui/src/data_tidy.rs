//! Leftovers of earlier versions in VANTA's data folder, cleared once at
//! start: the folders an app's own picture was kept in before
//! (`app-icons`, `app-icons-2`, `app-icons-3`), and an old copy of a
//! settings file that did not parse.
//!
//! A picture the current folder does not have is moved over first, newest
//! folder first: for an app VANTA has given another look, the kept picture
//! is the only record of its own.

use std::path::Path;
use std::time::{Duration, SystemTime};

/// Where an app's own picture is kept now.
pub const ICONS: &str = "app-icons-4";
/// Where it was kept before, newest first.
const OLD_ICONS: [&str; 3] = ["app-icons-3", "app-icons-2", "app-icons"];
/// The settings file as it was when it last failed to parse.
const CORRUPT_SETTINGS: &str = "vanta-settings.json.corrupt";
/// How long that copy is kept: long enough to look at what went wrong.
const KEEP_CORRUPT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// What [`tidy`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tidied {
    pub pictures_moved: usize,
    pub folders_removed: usize,
    pub old_copy_removed: bool,
}

impl Tidied {
    fn anything(&self) -> bool {
        self.pictures_moved > 0 || self.folders_removed > 0 || self.old_copy_removed
    }
}

/// Clears the leftovers in `dir`. Does nothing, and costs four looks at
/// the disk, when there are none.
pub fn tidy(dir: &Path, now: SystemTime) -> Tidied {
    let mut done = Tidied::default();
    let current = dir.join(ICONS);
    for old in OLD_ICONS {
        let old = dir.join(old);
        let Ok(entries) = std::fs::read_dir(&old) else {
            continue;
        };
        for entry in entries.flatten() {
            let from = entry.path();
            let to = current.join(entry.file_name());
            if from.is_file() && !to.exists() {
                let _ = std::fs::create_dir_all(&current);
                if std::fs::rename(&from, &to).is_ok() {
                    done.pictures_moved += 1;
                }
            }
        }
        if std::fs::remove_dir_all(&old).is_ok() {
            done.folders_removed += 1;
        }
    }
    let copy = dir.join(CORRUPT_SETTINGS);
    let old_enough = std::fs::metadata(&copy)
        .and_then(|m| m.modified())
        .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > KEEP_CORRUPT));
    if old_enough {
        done.old_copy_removed = std::fs::remove_file(&copy).is_ok();
    }
    done
}

/// [`tidy`] off the caller's thread, with a line in the log when it did
/// something.
pub fn start(dir: std::path::PathBuf) {
    let _ = std::thread::Builder::new()
        .name("data tidy".into())
        .spawn(move || {
            let done = tidy(&dir, SystemTime::now());
            if done.anything() {
                tzt_core::debug::append_debug_log(
                    &dir,
                    &format!(
                        "data folder: {} pictures moved, {} old folders removed, old settings copy removed: {}",
                        done.pictures_moved, done.folders_removed, done.old_copy_removed
                    ),
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vanta-tidy-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(dir: &Path, folder: &str, file: &str, text: &str) {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
        std::fs::write(dir.join(folder).join(file), text).unwrap();
    }

    #[test]
    fn old_picture_folders_go_and_only_missing_pictures_move_newest_first() {
        let dir = scratch("icons");
        put(&dir, "app-icons", "a.png", "a from 1");
        put(&dir, "app-icons", "b.png", "b from 1");
        put(&dir, "app-icons-3", "b.png", "b from 3");
        put(&dir, "app-icons-3", "c.png", "c from 3");
        put(&dir, ICONS, "c.png", "c now");

        let done = tidy(&dir, SystemTime::now());

        assert_eq!(done.pictures_moved, 2);
        assert_eq!(done.folders_removed, 2);
        let read = |f: &str| std::fs::read_to_string(dir.join(ICONS).join(f)).unwrap();
        assert_eq!(read("a.png"), "a from 1");
        assert_eq!(read("b.png"), "b from 3");
        assert_eq!(read("c.png"), "c now");
        assert!(!dir.join("app-icons").exists());
        assert!(!dir.join("app-icons-3").exists());
        // A second run finds nothing to do.
        assert_eq!(tidy(&dir, SystemTime::now()), Tidied::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copy_of_broken_settings_is_kept_a_week_then_removed() {
        let dir = scratch("copy");
        std::fs::write(dir.join(CORRUPT_SETTINGS), "{").unwrap();
        let now = SystemTime::now();

        assert!(!tidy(&dir, now + Duration::from_secs(24 * 60 * 60)).old_copy_removed);
        assert!(dir.join(CORRUPT_SETTINGS).exists());

        assert!(tidy(&dir, now + KEEP_CORRUPT + Duration::from_secs(60)).old_copy_removed);
        assert!(!dir.join(CORRUPT_SETTINGS).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_else_in_the_folder_is_touched() {
        let dir = scratch("rest");
        put(&dir, "replay", "clip.mp4", "x");
        std::fs::write(dir.join("vanta-settings.json"), "{}").unwrap();
        assert_eq!(tidy(&dir, SystemTime::now()), Tidied::default());
        assert!(dir.join("replay").join("clip.mp4").exists());
        assert!(dir.join("vanta-settings.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
